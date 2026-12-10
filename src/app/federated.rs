use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use eframe::egui::{self, Context, RichText, Ui};

use crate::provider::RemoteTrack;

use super::{Event, MusicApp, RemoteSelection};

const SEARCH_WORKERS: usize = 4;

#[derive(Default)]
pub(super) struct Panel {
    query: String,
    submitted: String,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    groups: Vec<Group>,
}

struct Group {
    source: String,
    name: String,
    result: Option<Result<Vec<RemoteTrack>, String>>,
}

pub(super) struct Update {
    generation: u64,
    source: String,
    result: Result<Vec<RemoteTrack>, String>,
}

impl MusicApp {
    fn start_federated(&mut self, ctx: &Context) {
        let query = self.federated.query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        if let Some(previous) = self.federated.cancel.take() {
            previous.store(true, Ordering::Relaxed);
        }
        self.federated.generation = self.federated.generation.wrapping_add(1);
        let generation = self.federated.generation;
        self.federated.submitted = query.clone();
        let providers: Vec<_> = self
            .providers
            .iter()
            .filter(|provider| {
                provider.can("search") && provider.can("stream") && !provider.needs_configuration()
            })
            .cloned()
            .collect();
        self.federated.groups = providers
            .iter()
            .map(|provider| Group {
                source: provider.id.clone(),
                name: provider.name.clone(),
                result: None,
            })
            .collect();
        if providers.is_empty() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.federated.cancel = Some(cancel.clone());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let workers = providers.len().min(SEARCH_WORKERS);
        std::thread::spawn(move || {
            let pending = Mutex::new(providers.into_iter());
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        while !cancel.load(Ordering::Relaxed) {
                            let Some(provider) = pending.lock().unwrap().next() else {
                                break;
                            };
                            let result = provider.search(&query, 0).map(|result| result.tracks);
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            if tx
                                .send(Event::Federated(Update {
                                    generation,
                                    source: provider.id,
                                    result,
                                }))
                                .is_err()
                            {
                                break;
                            }
                            ctx.request_repaint();
                        }
                    });
                }
            });
        });
    }

    pub(super) fn receive_federated(&mut self, update: Update) {
        if update.generation == self.federated.generation
            && let Some(group) = self
                .federated
                .groups
                .iter_mut()
                .find(|group| group.source == update.source)
        {
            group.result = Some(update.result);
        }
    }

    fn play_federated(&mut self, ctx: &Context, source: &str, track: RemoteTrack) {
        let Some(provider) = self
            .providers
            .iter()
            .find(|provider| provider.id == source)
            .cloned()
        else {
            self.show_error("这个音源当前不可用。可以刷新音源后重新搜索。");
            return;
        };
        let radio = provider.native_roamdial();
        self.play_single_remote(
            ctx,
            RemoteSelection {
                provider,
                track,
                radio,
            },
        );
    }

    pub(super) fn federated_view(&mut self, ui: &mut Ui) {
        ui.heading("多音源联搜");
        let mut submit = false;
        ui.horizontal_wrapped(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.federated.query)
                    .hint_text("歌曲、歌手或节目")
                    .desired_width((ui.available_width() - 88.0).clamp(120.0, 360.0)),
            );
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            submit = ui
                .add_enabled(
                    !self.federated.query.trim().is_empty(),
                    super::view::accent_button("联搜"),
                )
                .clicked()
                || enter;
            if ui.button("音源库").clicked() {
                self.open_source_library();
            }
        });
        if submit {
            self.start_federated(ui.ctx());
        }

        let total = self.federated.groups.len();
        if total == 0 {
            ui.label(if self.federated.submitted.is_empty() {
                "同时搜索已启用且支持搜索的音源。"
            } else {
                "当前没有可联搜的音源。请从音源库启用音源后再搜索。"
            });
            return;
        }
        let finished = self
            .federated
            .groups
            .iter()
            .filter(|group| group.result.is_some())
            .count();
        ui.horizontal_wrapped(|ui| {
            if finished < total {
                ui.spinner();
            }
            ui.label(format!(
                "“{}” · {finished}/{total} 个音源已返回",
                self.federated.submitted
            ));
        });
        let mut pick = None;
        egui::ScrollArea::vertical()
            .id_salt(("federated-results", self.federated.generation))
            .show(ui, |ui| {
                for group in &self.federated.groups {
                    let Some(result) = &group.result else {
                        ui.horizontal(|ui| {
                            ui.label(&group.name);
                            ui.label("搜索中…");
                        });
                        continue;
                    };
                    let tracks = match result {
                        Ok(tracks) if tracks.is_empty() => {
                            ui.horizontal(|ui| {
                                ui.strong(&group.name);
                                ui.label("暂无结果");
                            });
                            continue;
                        }
                        Ok(tracks) => tracks,
                        Err(error) => {
                            ui.horizontal_wrapped(|ui| {
                                ui.strong(&group.name);
                                let summary = error
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .chars()
                                    .take(140)
                                    .collect::<String>();
                                ui.colored_label(
                                    ui.visuals().error_fg_color,
                                    if summary.is_empty() {
                                        "搜索失败"
                                    } else {
                                        &summary
                                    },
                                );
                            });
                            continue;
                        }
                    };
                    egui::CollapsingHeader::new(format!("{} · {} 条", group.name, tracks.len()))
                        .id_salt(&group.source)
                        .default_open(true)
                        .show(ui, |ui| {
                            for track in tracks {
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .add_enabled(
                                            !track.unavailable,
                                            egui::Button::new(RichText::new(&track.title).strong())
                                                .truncate(),
                                        )
                                        .clicked()
                                    {
                                        pick = Some((group.source.clone(), track.clone()));
                                    }
                                    if !track.artist.is_empty() {
                                        ui.add(egui::Label::new(&track.artist).truncate());
                                    }
                                    if let Some(provider) = self
                                        .providers
                                        .iter()
                                        .find(|provider| provider.id == group.source)
                                    {
                                        super::view::jamendo_link(
                                            ui,
                                            provider,
                                            crate::provider::CatalogKind::Tracks,
                                            &track.id,
                                        );
                                    }
                                    if track.unavailable {
                                        ui.label("暂不可播");
                                    }
                                });
                            }
                        });
                }
            });
        if let Some((source, track)) = pick {
            self.play_federated(ui.ctx(), &source, track);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use super::*;
    use crate::platform::Platform;
    use crate::provider::Provider;

    #[test]
    fn grouped_tracks_play_through_their_own_source() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        for id in ["fixture-a", "fixture-b"] {
            let plugin = root.join(id);
            fs::create_dir_all(&plugin).unwrap();
            fs::write(
                plugin.join("plugin.json"),
                format!(r#"{{"id":"{id}","name":"{id}","version":"1.0.0","main":"index.js"}}"#),
            )
            .unwrap();
            fs::write(
                plugin.join("index.js"),
                format!(
                    r#"export function search({{ query }}) {{ return {{ tracks: [{{ id: "shared", name: "{id}: " + query }}] }}; }}
                       export function stream() {{ throw new Error("test audio unavailable"); }}"#
                ),
            ).unwrap();
        }
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.providers = Provider::discover(&root).unwrap();
        app.source = app
            .providers
            .iter()
            .position(|provider| provider.id == "fixture-a");
        let selected = app.source;
        app.federated.query = "test query".into();
        app.start_federated(&ctx);
        let generation = app.federated.generation;
        assert_eq!(app.federated.groups.len(), 2);
        app.receive_federated(Update {
            generation: generation.wrapping_sub(1),
            source: "fixture-b".into(),
            result: Err("stale result".into()),
        });
        assert!(
            app.federated
                .groups
                .iter()
                .all(|group| group.result.is_none())
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while app
            .federated
            .groups
            .iter()
            .any(|group| group.result.is_none())
        {
            assert!(Instant::now() < deadline, "fixture searches must finish");
            std::thread::sleep(Duration::from_millis(10));
            app.receive(&ctx);
        }
        for group in &app.federated.groups {
            let tracks = group.result.as_ref().unwrap().as_ref().unwrap();
            assert_eq!(tracks[0].id, "shared");
            assert_eq!(tracks[0].title, format!("{}: test query", group.source));
        }
        let track = app
            .federated
            .groups
            .iter()
            .find(|group| group.source == "fixture-b")
            .unwrap()
            .result
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()[0]
            .clone();
        app.play_federated(&ctx, "fixture-b", track);
        let selection = app.active_remote.as_ref().unwrap();
        assert_eq!(selection.provider.id, "fixture-b");
        assert_eq!(selection.track.id, "shared");
        assert_eq!(app.source, selected);
    }
}
