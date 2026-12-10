use std::collections::HashSet;

use eframe::egui::{self, Context, RichText, Ui};

use crate::model::{Queue, Repeat};
use crate::provider::{Catalog, CatalogKind, Provider, RemoteTrack};

use super::{Event, MusicApp, OnlineRequest, RemoteSelection};

const MAX_EXTRA_PAGES: usize = 64;

#[derive(Default)]
pub(super) struct OnlineQueue {
    tracks: Queue<RemoteSelection>,
    title: String,
    generation: u64,
    more: Option<Continuation>,
}

struct Continuation {
    provider: Provider,
    request: OnlineRequest,
    offset: usize,
    remaining_pages: usize,
    seen_ids: HashSet<String>,
}

impl OnlineQueue {
    pub(super) fn clear(&mut self) {
        self.tracks.clear();
        self.title.clear();
        self.more = None;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn can_step(&self) -> bool {
        self.tracks.items().len() > 1
    }

    pub(super) fn set_repeat(&mut self, repeat: Repeat) {
        self.tracks.repeat = repeat;
    }

    pub(super) fn set_shuffle(&mut self, shuffle: bool) {
        if self.tracks.shuffle() != shuffle {
            self.tracks.toggle_shuffle();
        }
    }

    fn next_index(&self) -> Option<usize> {
        let (order, at) = self.tracks.play_order();
        order.get(at? + 1).copied()
    }
}

impl MusicApp {
    pub(super) fn can_play_online_list(&self) -> bool {
        matches!(&self.remote_request, Some(OnlineRequest::Open(entry))
            if matches!(entry.kind, CatalogKind::Playlists | CatalogKind::Albums))
            && self
                .remote_rows
                .iter()
                .any(|track| !track.unavailable && !track.id.is_empty())
    }

    pub(super) fn play_online_list(&mut self, ctx: &Context, from: Option<usize>) {
        let Some(provider) = self.source.and_then(|i| self.providers.get(i)).cloned() else {
            return;
        };
        let tracks: Vec<_> = self
            .remote_rows
            .iter()
            .enumerate()
            .filter(|(_, track)| !track.unavailable && !track.id.is_empty())
            .map(|(index, track)| {
                (
                    index,
                    RemoteSelection {
                        provider: provider.clone(),
                        track: track.clone(),
                        radio: false,
                    },
                )
            })
            .collect();
        if tracks.is_empty() {
            return;
        }
        let index = from
            .and_then(|index| tracks.iter().position(|(original, _)| *original == index))
            .unwrap_or(0);
        self.online_queue.clear();
        self.online_queue.title = self.remote_title.clone();
        self.online_queue
            .set_repeat(self.library.session.queue.repeat);
        self.online_queue
            .set_shuffle(self.library.session.queue.shuffle());
        self.online_queue.tracks.replace(
            tracks.into_iter().map(|(_, selection)| selection).collect(),
            index,
        );
        if self.remote_more
            && let Some(request) = self.remote_request.clone()
        {
            self.online_queue.more = Some(Continuation {
                provider,
                request,
                offset: self.remote_next_offset,
                remaining_pages: MAX_EXTRA_PAGES,
                seen_ids: self
                    .remote_rows
                    .iter()
                    .map(|track| track.id.clone())
                    .collect(),
            });
            self.fetch_remote_queue_page(ctx);
        }
        self.play_queued_remote(ctx, index);
    }

    pub(super) fn play_single_remote(&mut self, ctx: &Context, selection: RemoteSelection) {
        self.online_queue.clear();
        self.play_from_source(ctx, selection);
    }

    pub(super) fn queue_online_next(&mut self, track: RemoteTrack) {
        let (Some(selection), Some(current)) =
            (self.online_selection(track), self.active_remote.as_ref())
        else {
            return;
        };
        let online = &mut self.online_queue;
        if online.tracks.items().is_empty() {
            online.title = current.provider.name.clone();
            online.set_repeat(self.library.session.queue.repeat);
            online.set_shuffle(self.library.session.queue.shuffle());
            online.tracks.replace(vec![current.clone()], 0);
        }
        let id = selection.track.id.clone();
        let source = selection.provider.id.clone();
        let title = selection.track.title.clone();
        if online.tracks.play_next(selection, |entry| {
            entry.track.id == id && entry.provider.id == source
        }) {
            self.message(format!("下一首播放《{title}》"));
        }
    }

    fn play_queued_remote(&mut self, ctx: &Context, index: usize) {
        if let Some(selection) = self.online_queue.tracks.select(index).cloned() {
            self.play_from_source(ctx, selection);
        }
    }

    fn fetch_remote_queue_page(&self, ctx: &Context) {
        if let Some(more) = &self.online_queue.more {
            let (provider, request, offset) =
                (more.provider.clone(), more.request.clone(), more.offset);
            let generation = self.online_queue.generation;
            self.send(ctx, move || {
                Event::RemoteQueuePage(generation, request.fetch(&provider, offset))
            });
        }
    }

    pub(super) fn receive_remote_queue_page(
        &mut self,
        ctx: &Context,
        generation: u64,
        result: Result<Catalog, String>,
    ) {
        if generation != self.online_queue.generation {
            return;
        }
        let Some(mut more) = self.online_queue.more.take() else {
            return;
        };
        if let Ok(page) = result {
            let len = page.tracks.len() + page.entries.len();
            let mut advanced = false;
            self.online_queue
                .tracks
                .extend(page.tracks.into_iter().filter_map(|track| {
                    if track.id.is_empty() || !more.seen_ids.insert(track.id.clone()) {
                        return None;
                    }
                    advanced = true;
                    (!track.unavailable).then(|| RemoteSelection {
                        provider: more.provider.clone(),
                        track,
                        radio: false,
                    })
                }));
            if !page.more {
                return;
            }
            more.remaining_pages -= 1;
            if advanced && more.remaining_pages > 0 {
                more.offset += len;
                self.online_queue.more = Some(more);
                self.fetch_remote_queue_page(ctx);
                return;
            }
        }
        if !self.error {
            self.message("有些曲目未能加载，将继续播放已入队的曲目。");
        }
    }

    pub(super) fn step_remote(&mut self, ctx: &Context, previous: bool, manual: bool) {
        let online = &mut self.online_queue;
        if !previous
            && online.more.is_some()
            && online.next_index().is_none()
            && (manual || online.tracks.repeat != Repeat::One)
        {
            return;
        }
        let selection = if previous {
            online.tracks.previous()
        } else {
            online.tracks.next(manual)
        };
        if let Some(selection) = selection.cloned() {
            self.play_from_source(ctx, selection);
        } else if !manual {
            self.player.pause();
        }
    }

    pub(super) fn remote_playback_failed(&mut self, ctx: &Context, error: &str) {
        self.show_playback_error(error);
        if !self.offer_playback_login
            && error.trim_start().starts_with("unavailable:")
            && let Some(index) = self.online_queue.next_index()
            && let Some(selection) = &self.active_remote
        {
            let message = format!("已跳过《{}》。{}", selection.track.title, self.notice);
            self.play_queued_remote(ctx, index);
            self.message(message);
        }
    }

    pub(super) fn remote_queue_view(&mut self, ui: &mut Ui) {
        ui.heading("播放队列");
        let (order, at) = self.online_queue.tracks.play_order();
        let total = order.len();
        if total == 0 {
            if let Some(selection) = &self.active_remote {
                ui.label(&selection.track.title);
                ui.label(&selection.provider.name);
                super::view::jamendo_link(
                    ui,
                    &selection.provider,
                    CatalogKind::Tracks,
                    &selection.track.id,
                );
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(&self.online_queue.title);
            ui.label(format!(
                "{} / {} 首",
                at.map_or(0, |index| index + 1),
                total
            ));
            if self.online_queue.more.is_some() {
                ui.spinner();
                ui.label("正在加载余下曲目");
            }
        });
        let mut play = None;
        egui::ScrollArea::vertical()
            .id_salt("online-play-queue")
            .show_rows(ui, 44.0, total, |ui, range| {
                for index in range {
                    let item = order[index];
                    let selection = &self.online_queue.tracks.items()[item];
                    let track = &selection.track;
                    ui.vertical(|ui| {
                        if ui
                            .add(
                                egui::Button::selectable(at == Some(index), &track.title)
                                    .truncate(),
                            )
                            .clicked()
                        {
                            play = Some(item);
                        }
                        ui.horizontal(|ui| {
                            super::view::jamendo_link(
                                ui,
                                &selection.provider,
                                CatalogKind::Tracks,
                                &track.id,
                            );
                            if !track.artist.is_empty() {
                                ui.add(
                                    egui::Label::new(RichText::new(&track.artist).weak())
                                        .truncate(),
                                );
                            }
                        });
                    });
                }
            });
        if let Some(index) = play {
            self.play_queued_remote(ui.ctx(), index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{platform::Platform, provider::CatalogEntry};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "requires an approved local installation and a live managed Jamendo service"]
    fn live_managed_jamendo_search_and_playlist_advance() {
        let platform = Platform::default();
        let device_data = platform.data_dir().unwrap();
        assert!(device_data.join("licenses/installation.v1.enc").is_file());
        let installation =
            crate::authorization::InstallationVault::new(platform.clone(), device_data)
                .load_or_create()
                .unwrap();
        assert_eq!(
            installation.status(),
            crate::authorization::InstallationStatus::Approved
        );
        let ctx = Context::default();
        let temp = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, platform.clone(), temp.path().into()).unwrap();
        let mut provider = Provider::builtin_public(&temp.path().join("plugins"))
            .into_iter()
            .find(Provider::is_jamendo)
            .unwrap();
        provider.set_platform(platform);
        provider.set_jamendo_installation(Some(&installation));
        assert!(!provider.needs_configuration());
        let search = provider.search("jazz", 0).unwrap();
        assert!(search.tracks.iter().any(|track| !track.unavailable));
        let (entry, catalog) = if let Ok(id) = std::env::var("IMUSIC_LIVE_JAMENDO_PLAYLIST") {
            let entry = CatalogEntry {
                kind: CatalogKind::Playlists,
                id,
                name: String::new(),
                description: String::new(),
                image_url: String::new(),
            };
            let catalog = provider.catalog_open(&entry, 0).unwrap();
            (entry, catalog)
        } else {
            ["jazz", "instrumental", "ambient"]
                .iter()
                .find_map(|query| {
                    let lists = provider
                        .catalog_search(query, CatalogKind::Playlists, 0)
                        .unwrap();
                    lists.entries.into_iter().take(8).find_map(|entry| {
                        let result = provider.catalog_open(&entry, 0).ok()?;
                        ((2..=8).contains(&result.tracks.len())
                            && result.tracks.iter().all(|track| !track.unavailable))
                        .then_some((entry, result))
                    })
                })
                .expect("no short, fully playable Jamendo playlist was found")
        };
        let expected: Vec<_> = catalog
            .tracks
            .iter()
            .map(|track| track.id.clone())
            .collect();
        assert!(
            (2..=8).contains(&expected.len()),
            "choose a public playlist with 2–8 tracks"
        );
        assert!(catalog.tracks.iter().all(|track| !track.unavailable));
        println!(
            "SEARCH {} results; playlist {:?}, {} tracks",
            search.tracks.len(),
            catalog.title,
            expected.len()
        );
        app.providers = vec![provider];
        app.source = Some(0);
        app.remote_request = Some(OnlineRequest::Open(entry));
        app.remote_title = catalog.title;
        app.remote_rows = catalog.tracks;
        app.player.set_volume(0.0);
        app.play_online_list(&ctx, None);
        for id in &expected {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                app.receive(&ctx);
                let active = app.active_remote.as_ref().unwrap();
                if &active.track.id == id && !app.waiting_track {
                    assert!(app.player.is_loaded(), "audio did not load: {}", app.notice);
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "expected track {id}: {}",
                    app.notice
                );
                let _ = ctx.run(egui::RawInput::default(), |ctx| app.update_music(ctx));
                std::thread::sleep(Duration::from_millis(25));
            }
            let duration = app
                .player
                .duration()
                .expect("Jamendo track has no duration");
            app.player
                .seek(duration.saturating_sub(Duration::from_millis(600)))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(7);
            while !app.player.has_ended() {
                assert!(
                    Instant::now() < deadline,
                    "track {id} did not reach its end"
                );
                std::thread::sleep(Duration::from_millis(25));
            }
            println!(
                "TRACK_END {id}: {}",
                app.active_remote.as_ref().unwrap().track.title
            );
            let _ = ctx.run(egui::RawInput::default(), |ctx| app.update_music(ctx));
        }
        assert!(
            app.player.is_paused(),
            "the last track must stop in sequential mode"
        );
        println!("PLAYLIST_CONTINUITY_VERIFIED from first to last");
    }

    #[test]
    fn paginated_playlist_continues_and_does_not_skip_a_login_prompt() {
        let ctx = Context::default();
        let root = tempfile::tempdir().unwrap();
        let plugins = root.path().join("plugins");
        let fixture = plugins.join("playlist-fixture");
        fs::create_dir_all(&fixture).unwrap();
        fs::write(
            fixture.join("plugin.json"),
            r#"{"id":"playlist-fixture","name":"Fixture","version":"1.0.0","main":"index.js"}"#,
        )
        .unwrap();
        fs::write(
            fixture.join("index.js"),
            r#"
            export function stream() { throw new Error("fixture"); }
            export function playlist({offset}) {
                if (offset !== 1) throw new Error("unexpected offset");
                return { tracks: [{id:"first", name:"First"}, {id:"second", name:"Second"},
                                  {id:"third", name:"Third"}] };
            }
        "#,
        )
        .unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), root.path().into()).unwrap();
        app.providers = Provider::discover(&plugins).unwrap();
        app.source = Some(0);
        app.remote_request = Some(OnlineRequest::Open(CatalogEntry {
            kind: CatalogKind::Playlists,
            id: "fixture-list".into(),
            name: "Fixture list".into(),
            description: String::new(),
            image_url: String::new(),
        }));
        app.remote_rows = vec![RemoteTrack {
            id: "first".into(),
            title: "First".into(),
            ..Default::default()
        }];
        app.remote_more = true;
        app.remote_next_offset = 1;
        app.play_online_list(&ctx, None);
        let id = |app: &MusicApp| app.active_remote.as_ref().unwrap().track.id.clone();
        assert_eq!(id(&app), "first");
        app.step_remote(&ctx, false, false);
        assert_eq!(id(&app), "first");
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.online_queue.more.is_some() {
            assert!(
                Instant::now() < deadline,
                "playlist pagination did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
            app.receive(&ctx);
        }
        assert_eq!(app.online_queue.tracks.items().len(), 3);
        app.remote_playback_failed(&ctx, "unavailable: 需要 VIP 或没有版权");
        assert_eq!(id(&app), "second");
        app.remote_playback_failed(&ctx, "signIn: 请先扫码登录");
        assert_eq!(id(&app), "second");
        assert!(app.offer_playback_login);
        app.step_remote(&ctx, false, true);
        assert_eq!(id(&app), "third");
        app.online_queue.set_repeat(Repeat::All);
        app.step_remote(&ctx, false, false);
        assert_eq!(id(&app), "first");
    }
}
