use eframe::egui::{self, Align, Color32, Frame, Layout, Margin, RichText, Ui, vec2};

use super::{
    BG, CatalogKind, MusicApp, OnlineRequest, TEXT, online_description, record_mark, source_button,
};

impl MusicApp {
    pub(super) fn kugou_discovery(&mut self, ui: &mut Ui, accent: Color32) {
        let mut action = None;
        let entries = self.remote_entries.clone();
        let tracks = self.remote_rows.clone();
        let palette = ui.visuals().window_fill;
        egui::ScrollArea::vertical()
            .id_salt("imusic-kugou-discovery")
            .show(ui, |ui| {
                let hero = entries
                    .iter()
                    .find(|e| e.id == "daily")
                    .or_else(|| entries.iter().find(|e| e.id == "discover"));
                Frame::new()
                    .fill(palette)
                    .corner_radius(18)
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("发现音乐").size(27.0).color(TEXT).strong());
                            if ui.button("个人曲库").clicked() {
                                self.open_source_account(ui.ctx(), false);
                            }
                        });
                        if let Some(entry) = hero {
                            ui.label(RichText::new(&entry.name).size(18.0).color(accent).strong());
                            if !entry.description.is_empty() {
                                ui.label(online_description(&entry.description));
                            }
                            if ui.add(source_button("打开推荐", accent)).clicked() {
                                action = Some(OnlineRequest::Open(entry.clone()));
                            }
                        }
                    });
                let sections: Vec<_> = entries
                    .iter()
                    .filter(|entry| entry.kind == CatalogKind::Browse)
                    .collect();
                if !sections.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for entry in sections {
                            if Some(entry.id.as_str()) != hero.map(|entry| entry.id.as_str())
                                && ui.button(&entry.name).clicked()
                            {
                                action = Some(OnlineRequest::Open(entry.clone()));
                            }
                        }
                    });
                }
                let playlists: Vec<_> = entries
                    .iter()
                    .filter(|entry| entry.kind == CatalogKind::Playlists)
                    .collect();
                if !playlists.is_empty() {
                    ui.add_space(8.0);
                    ui.heading("推荐歌单");
                    let columns = ((ui.available_width() / 138.0) as usize).clamp(1, 5);
                    let gap = ui.spacing().item_spacing.x;
                    let width = ((ui.available_width() - gap * (columns - 1) as f32)
                        / columns as f32)
                        .floor();
                    for row in playlists.chunks(columns) {
                        ui.horizontal_top(|ui| {
                            for entry in row {
                                ui.allocate_ui_with_layout(
                                    vec2(width, 150.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        Frame::new()
                                            .fill(palette)
                                            .corner_radius(11)
                                            .inner_margin(Margin::same(8))
                                            .show(ui, |ui| {
                                                let inner = (width - 16.0).max(1.0);
                                                ui.set_width(inner);
                                                let art = vec2(inner, 92.0);
                                                let clicked = if let Some(texture) =
                                                    self.kugou_art.get(&entry.id)
                                                {
                                                    ui.add(
                                                        egui::Image::new(texture)
                                                            .fit_to_exact_size(art)
                                                            .maintain_aspect_ratio(true)
                                                            .corner_radius(7)
                                                            .sense(egui::Sense::click()),
                                                    )
                                                    .clicked()
                                                } else {
                                                    ui.allocate_ui_with_layout(
                                                        art,
                                                        Layout::centered_and_justified(
                                                            egui::Direction::LeftToRight,
                                                        ),
                                                        |ui| {
                                                            let response = ui.add_sized(
                                                                art,
                                                                egui::Button::new("打开歌单").fill(
                                                                    BG.lerp_to_gamma(accent, 0.36),
                                                                ),
                                                            );
                                                            response.clicked()
                                                        },
                                                    )
                                                    .inner
                                                };
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(&entry.name).strong(),
                                                        )
                                                        .frame(false)
                                                        .truncate(),
                                                    )
                                                    .clicked()
                                                    || clicked
                                                {
                                                    action =
                                                        Some(OnlineRequest::Open((*entry).clone()));
                                                }
                                            });
                                    },
                                );
                            }
                        });
                    }
                }
                if !tracks.is_empty() {
                    ui.heading("推荐歌曲");
                    for track in tracks {
                        ui.horizontal(|ui| {
                            record_mark(ui, 30.0, 0);
                            if ui
                                .add_enabled(
                                    !track.unavailable,
                                    egui::Button::new(&track.title).truncate(),
                                )
                                .clicked()
                            {
                                self.play_remote(ui.ctx(), track.clone());
                            }
                            if !track.artist.is_empty() {
                                ui.add(egui::Label::new(&track.artist).truncate());
                            }
                        });
                    }
                }
            });
        if let Some(action) = action {
            self.browse_online(ui.ctx(), action);
        }
    }
}
