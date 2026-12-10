use std::collections::BTreeMap;
use std::time::Duration;

mod kugou;

use eframe::egui::{
    self, Align, Color32, Context, Frame, Layout, Margin, RichText, Stroke, Ui, Vec2, vec2,
};

use super::source::SourceKind;
use super::{CatalogKind, Event, MusicApp, OnlineRequest, Page, Repeat};
use crate::platform::APP_NAME;

const BG: Color32 = Color32::from_rgb(16, 22, 21);
const PANEL: Color32 = Color32::from_rgb(22, 30, 28);
const SURFACE: Color32 = Color32::from_rgb(32, 43, 39);
const TEXT: Color32 = Color32::from_rgb(241, 245, 237);
const MUTED: Color32 = Color32::from_rgb(157, 176, 163);
const ACCENT: Color32 = Color32::from_rgb(195, 235, 155);
const ERROR: Color32 = Color32::from_rgb(253, 169, 151);

pub(super) fn style(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    apply_palette(ctx, BG, PANEL, SURFACE, ACCENT);
}

fn apply_palette(
    ctx: &Context,
    background: Color32,
    panel: Color32,
    surface: Color32,
    accent: Color32,
) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = background;
    style.visuals.window_fill = panel;
    style.visuals.extreme_bg_color = background;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = panel.lerp_to_gamma(accent, 0.26);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, accent);
    style.visuals.widgets.inactive.bg_fill = surface;
    style.visuals.widgets.inactive.weak_bg_fill = surface;
    let hovered = surface.lerp_to_gamma(accent, 0.20);
    style.visuals.widgets.hovered.bg_fill = hovered;
    style.visuals.widgets.hovered.weak_bg_fill = hovered;
    style.visuals.widgets.active.bg_fill = surface.lerp_to_gamma(accent, 0.30);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, accent);
    style.spacing.item_spacing = vec2(9.0, 8.0);
    style.spacing.button_padding = vec2(12.0, 7.0);
    style.spacing.interact_size.y = 34.0;
    ctx.set_style_of(egui::Theme::Dark, style);
}

impl MusicApp {
    pub(super) fn render(&mut self, ctx: &Context) {
        let (accent, background, panel, surface) = self
            .source
            .and_then(|i| self.providers.get(i))
            .map_or((ACCENT, BG, PANEL, SURFACE), |provider| {
                let kind = SourceKind::of(provider);
                let accent = kind.accent(&provider.id);
                let (background, panel) = kind.window_colors(&provider.id);
                (accent, background, panel, panel.lerp_to_gamma(accent, 0.10))
            });
        let current = ctx.style();
        if current.visuals.panel_fill != background
            || current.visuals.selection.stroke.color != accent
        {
            apply_palette(ctx, background, panel, surface, accent);
        }
        let compact = ctx.content_rect().width() < 680.0;
        egui::TopBottomPanel::top("header")
            .frame(
                Frame::new()
                    .fill(panel)
                    .inner_margin(Margin::symmetric(19, 11)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    record_mark(ui, 26.0, 0);
                    ui.label(
                        RichText::new(APP_NAME)
                            .size(if compact { 19.0 } else { 23.0 })
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.nav(
                            ui,
                            concat!("更新 v", env!("CARGO_PKG_VERSION")),
                            Page::Update,
                        );
                        if !compact {
                            self.nav(ui, "队列", Page::Queue);
                            self.nav(ui, "正在播放", Page::NowPlaying);
                        }
                    });
                });
                if compact {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().button_padding.x = 8.0;
                        for (label, page) in nav_items() {
                            self.nav(ui, label, page);
                        }
                        self.nav(ui, "正在播放", Page::NowPlaying);
                        self.nav(ui, "队列", Page::Queue);
                        ui.menu_button("歌单", |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(240.0)
                                .show(ui, |ui| {
                                    for (id, name) in self.playlists() {
                                        self.nav(ui, &name, Page::Playlist(id));
                                    }
                                    if ui.button("＋ 歌单").clicked() {
                                        self.show_list_form = !self.show_list_form;
                                        ui.close();
                                    }
                                });
                        });
                    });
                    self.playlist_form(ui);
                }
            });
        egui::TopBottomPanel::bottom("transport")
            .frame(
                Frame::new()
                    .fill(panel)
                    .stroke(Stroke::new(1.0_f32, panel.lerp_to_gamma(accent, 0.4)))
                    .inner_margin(Margin::symmetric(15, 8)),
            )
            .show(ctx, |ui| self.transport(ui, compact));
        if !compact {
            egui::SidePanel::left("navigation")
                .exact_width(181.0)
                .resizable(false)
                .frame(Frame::new().fill(panel).inner_margin(Margin::same(15)))
                .show(ctx, |ui| {
                    ui.label(RichText::new("音乐库").color(MUTED).size(13.0));
                    ui.add_space(3.0);
                    for (label, page) in nav_items() {
                        self.nav(ui, label, page);
                    }
                    ui.add_space(20.0);
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new("我的歌单").color(MUTED).size(13.0));
                        if ui.small_button("＋").on_hover_text("新建歌单").clicked() {
                            self.show_list_form = !self.show_list_form;
                        }
                    });
                    self.playlist_form(ui);
                    egui::ScrollArea::vertical()
                        .id_salt("desktop-lists")
                        .show(ui, |ui| {
                            for (id, name) in self.playlists() {
                                self.nav(ui, &name, Page::Playlist(id));
                            }
                        });
                });
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(background)
                    .inner_margin(Margin::symmetric(if compact { 13 } else { 25 }, 17)),
            )
            .show(ctx, |ui| {
                if !self.notice.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("×").on_hover_text("关闭提示").clicked() {
                            self.notice.clear();
                            self.offer_playback_login = false;
                        }
                        ui.add(
                            egui::Label::new(RichText::new(&self.notice).color(if self.error {
                                ERROR
                            } else {
                                ACCENT
                            }))
                            .wrap(),
                        );
                        if self.offer_playback_login
                            && let Some(active) = self.active_remote.as_ref()
                            && let Some(index) = self.providers.iter().position(|provider| {
                                provider.id == active.provider.id && provider.can_sign_in()
                            })
                            && ui.add(source_button("扫码登录此音源", accent)).clicked()
                        {
                            if self.source != Some(index) {
                                self.source = Some(index);
                                self.reset_source_view();
                            }
                            self.open_source_account(ui.ctx(), true);
                        }
                    });
                }
                let page = self.page.clone();
                match page {
                    Page::Online => self.online_view(ui),
                    Page::Federated => self.federated_view(ui),
                    Page::Sources => self.community_view(ui),
                    Page::NowPlaying => self.now_playing(ui),
                    Page::Queue => self.queue_view(ui),
                    Page::Update => {
                        egui::ScrollArea::vertical()
                            .id_salt("update-page")
                            .show(ui, |ui| self.update_view(ui));
                    }
                    Page::Albums => self.groups(ui, true),
                    Page::Artists => self.groups(ui, false),
                    page => self.catalog(ui, page),
                }
            });
        self.render_source_account(ctx);
    }

    fn nav(&mut self, ui: &mut Ui, label: &str, page: Page) {
        let selected = self.page == page;
        if ui
            .add(egui::Button::selectable(
                selected,
                RichText::new(label).color(if selected {
                    ui.visuals().selection.stroke.color
                } else {
                    TEXT
                }),
            ))
            .clicked()
        {
            self.page = page;
        }
    }

    fn playlists(&self) -> Vec<(String, String)> {
        self.library
            .playlists
            .iter()
            .map(|list| (list.id.clone(), list.name.clone()))
            .collect()
    }

    fn playlist_form(&mut self, ui: &mut Ui) {
        if !self.show_list_form {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.playlist_name)
                    .hint_text("歌单名称")
                    .desired_width(100.0),
            );
            if ui
                .add_enabled(
                    !self.playlist_name.trim().is_empty(),
                    egui::Button::new("创建"),
                )
                .clicked()
            {
                let id = self.library.create_playlist(self.playlist_name.trim());
                self.playlist_name.clear();
                self.show_list_form = false;
                self.page = Page::Playlist(id);
                self.persist();
            }
        });
    }

    fn catalog(&mut self, ui: &mut Ui, page: Page) {
        let mut playlist = None;
        let (title, ids): (String, Vec<String>) = match page {
            Page::Favorites => ("喜欢的歌曲".into(), self.library.liked.clone()),
            Page::Recent => ("最近播放".into(), self.library.recent.clone()),
            Page::Album(name) => {
                let ids = self
                    .library
                    .tracks
                    .iter()
                    .filter(|t| t.album == name)
                    .map(|t| t.id.clone())
                    .collect();
                (name, ids)
            }
            Page::Artist(name) => {
                let ids = self
                    .library
                    .tracks
                    .iter()
                    .filter(|t| t.artist_names().iter().any(|artist| *artist == name))
                    .map(|t| t.id.clone())
                    .collect();
                (name, ids)
            }
            Page::Playlist(id) => {
                let Some(list) = self.library.playlists.iter().find(|p| p.id == id) else {
                    return;
                };
                playlist = Some(id);
                (list.name.clone(), list.tracks.clone())
            }
            _ => (
                "本地歌曲".into(),
                self.library
                    .search(self.search.trim())
                    .iter()
                    .map(|t| t.id.clone())
                    .collect(),
            ),
        };
        section_title(ui, &title, &format!("{} 首歌曲", ids.len()));
        if self.page == Page::Library {
            ui.horizontal_wrapped(|ui| {
                let label = if cfg!(target_os = "android") {
                    "扫描设备音乐"
                } else {
                    "导入歌曲"
                };
                if ui
                    .add_enabled(!self.importing, accent_button(label))
                    .clicked()
                {
                    self.import_picker(ui.ctx(), false);
                }
                if cfg!(target_os = "windows")
                    && ui
                        .add_enabled(!self.importing, egui::Button::new("导入文件夹"))
                        .clicked()
                {
                    self.import_picker(ui.ctx(), true);
                }
                if ui.button("输入路径").clicked() {
                    self.show_path = !self.show_path;
                }
                if !self.library.folders.is_empty() && ui.button("管理文件夹").clicked() {
                    self.show_folders = !self.show_folders;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("搜索歌曲、专辑或艺术家")
                        .desired_width(206.0),
                );
            });
            if self.show_path {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.path)
                            .hint_text("音频文件或文件夹路径")
                            .desired_width(210.0),
                    );
                    if ui
                        .add_enabled(
                            !self.path.trim().is_empty(),
                            egui::Button::new("加入资料库"),
                        )
                        .clicked()
                    {
                        let path = self.path.trim().trim_matches('"').into();
                        self.add_paths(&[path]);
                    }
                });
            }
            if self.show_folders {
                for path in self.library.folders.clone() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(path.display().to_string());
                        if ui.button("从资料库移除").clicked() && self.library.remove_folder(&path)
                        {
                            self.persist();
                        }
                    });
                }
            }
        } else if let Some(id) = playlist.as_deref() {
            let (rename, delete) = ui
                .horizontal(|ui| {
                    (
                        ui.button("重命名").clicked(),
                        ui.button("删除此歌单").clicked(),
                    )
                })
                .inner;
            if rename {
                self.rename_list = Some((id.to_owned(), title.clone()));
            }
            if delete {
                self.library.delete_playlist(id);
                self.rename_list = None;
                self.page = Page::Library;
                self.persist();
                return;
            }
            if let Some((list, name)) = self.rename_list.as_mut().filter(|(list, _)| list == id) {
                let (save, cancel) = ui
                    .horizontal_wrapped(|ui| {
                        ui.add(egui::TextEdit::singleline(name).desired_width(160.0));
                        (
                            ui.add_enabled(!name.trim().is_empty(), egui::Button::new("保存名称"))
                                .clicked(),
                            ui.button("取消").clicked(),
                        )
                    })
                    .inner;
                if save {
                    self.library.rename_playlist(list, name.trim());
                    self.persist();
                }
                if save || cancel {
                    self.rename_list = None;
                }
            }
        }
        if ids.is_empty() {
            empty(
                ui,
                if self.page == Page::Library && self.search.is_empty() {
                    "导入音乐后，歌曲会显示在这里。"
                } else {
                    "这里还没有歌曲。"
                },
            );
            return;
        }
        ui.add_space(8.0);
        if ui.button("播放全部").clicked() {
            self.library.session.queue.replace(ids.clone(), 0);
            self.play_current(ui.ctx(), 0);
        }
        self.track_list(ui, &ids, playlist.as_deref(), false);
    }

    fn track_list(&mut self, ui: &mut Ui, ids: &[String], playlist: Option<&str>, queue: bool) {
        egui::ScrollArea::vertical()
            .id_salt("track-rows")
            .auto_shrink([false, false])
            .show_rows(ui, 53.0, ids.len(), |ui, range| {
                for index in range {
                    let id = &ids[index];
                    let Some(track) = self.library.track(id).cloned() else {
                        continue;
                    };
                    let liked = self.library.liked.contains(id);
                    let active = self.active_local.as_deref() == Some(id);
                    let lists = self.playlists();
                    ui.push_id(index, |ui| {
                        Frame::new()
                            .fill(if active { SURFACE } else { BG })
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    record_mark(ui, 36.0, index);
                                    let action_width = if ui.available_width() < 390.0 {
                                        103.0
                                    } else {
                                        160.0
                                    };
                                    ui.allocate_ui_with_layout(
                                        vec2((ui.available_width() - action_width).max(54.0), 40.0),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            let label = RichText::new(&track.title)
                                                .strong()
                                                .color(if active { ACCENT } else { TEXT });
                                            if ui
                                                .add(
                                                    egui::Button::new(label)
                                                        .frame(false)
                                                        .truncate(),
                                                )
                                                .clicked()
                                            {
                                                if queue {
                                                    self.library.session.queue.select(index);
                                                } else {
                                                    self.library
                                                        .session
                                                        .queue
                                                        .replace(ids.to_vec(), index);
                                                }
                                                self.play_current(ui.ctx(), 0);
                                            }
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(if track.artist.is_empty() {
                                                        "未知艺术家"
                                                    } else {
                                                        &track.artist
                                                    })
                                                    .color(MUTED)
                                                    .size(12.0),
                                                )
                                                .truncate(),
                                            );
                                        },
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.menu_button("⋯", |ui| {
                                            if queue {
                                                if ui.button("从队列移除").clicked() {
                                                    let was_current =
                                                        self.library.session.queue.current_index()
                                                            == Some(index);
                                                    self.library.session.queue.remove(index);
                                                    if was_current && self.active_local.is_some() {
                                                        self.player.stop();
                                                        self.active_local = None;
                                                        self.library.session.position_ms = 0;
                                                    }
                                                    self.persist();
                                                    ui.close();
                                                }
                                            } else if ui.button("加入播放队列").clicked() {
                                                self.library.session.queue.enqueue(id.clone());
                                                self.persist();
                                                ui.close();
                                            }
                                            if let Some(playlist) = playlist {
                                                if index > 0 && ui.button("上移一位").clicked()
                                                {
                                                    self.library.move_playlist_track(
                                                        playlist,
                                                        index,
                                                        index - 1,
                                                    );
                                                    self.persist();
                                                    ui.close();
                                                }
                                                if index + 1 < ids.len()
                                                    && ui.button("下移一位").clicked()
                                                {
                                                    self.library.move_playlist_track(
                                                        playlist,
                                                        index,
                                                        index + 1,
                                                    );
                                                    self.persist();
                                                    ui.close();
                                                }
                                                if ui.button("移出此歌单").clicked() {
                                                    self.library.remove_from_playlist(playlist, id);
                                                    self.persist();
                                                    ui.close();
                                                }
                                            }
                                            for (list_id, name) in lists {
                                                if ui.button(format!("加入 {name}")).clicked() {
                                                    self.library.add_to_playlist(&list_id, id);
                                                    self.persist();
                                                    ui.close();
                                                }
                                            }
                                        });
                                        if ui
                                            .button(
                                                RichText::new(if liked { "♥" } else { "♡" })
                                                    .color(if liked { ACCENT } else { MUTED }),
                                            )
                                            .on_hover_text("喜欢的歌曲")
                                            .clicked()
                                        {
                                            self.library.set_liked(id, !liked);
                                            self.persist();
                                        }
                                        if action_width >= 160.0 {
                                            ui.label(
                                                RichText::new(clock(track.duration_ms))
                                                    .color(MUTED)
                                                    .size(12.0),
                                            );
                                        }
                                    });
                                });
                            });
                    });
                }
            });
    }

    fn groups(&mut self, ui: &mut Ui, albums: bool) {
        let mut groups = BTreeMap::<String, usize>::new();
        for track in &self.library.tracks {
            if albums {
                if !track.album.is_empty() {
                    *groups.entry(track.album.clone()).or_default() += 1;
                }
            } else {
                for artist in track.artist_names() {
                    if !artist.is_empty() {
                        *groups.entry(artist.to_string()).or_default() += 1;
                    }
                }
            }
        }
        section_title(
            ui,
            if albums { "专辑" } else { "艺术家" },
            &format!("{} 项", groups.len()),
        );
        if groups.is_empty() {
            empty(ui, "导入带有标签的音频文件后，这里会按标签归类。");
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (name, count) in groups {
                    let title = RichText::new(format!("{name}\n{count} 首歌曲")).size(16.0);
                    if ui
                        .add(egui::Button::new(title).min_size(vec2(153.0, 72.0)))
                        .clicked()
                    {
                        self.page = if albums {
                            Page::Album(name)
                        } else {
                            Page::Artist(name)
                        };
                    }
                }
            });
        });
    }

    fn queue_view(&mut self, ui: &mut Ui) {
        if self.active_remote.is_some() {
            self.remote_queue_view(ui);
            return;
        }
        let ids = self.library.session.queue.items().to_vec();
        let (_, current) = self.library.session.queue.play_order();
        let detail = current.map_or_else(
            || format!("{} 首歌曲", ids.len()),
            |i| format!("队列中的第 {} 首 / 共 {} 首", i + 1, ids.len()),
        );
        section_title(ui, "播放队列", &detail);
        if ids.is_empty() {
            empty(ui, "播放歌曲或将歌曲加入队列。");
        } else {
            self.track_list(ui, &ids, None, true);
        }
    }

    fn online_view(&mut self, ui: &mut Ui) {
        let Some((selected, provider)) = self
            .source
            .and_then(|index| self.providers.get(index).map(|provider| (index, provider)))
        else {
            section_title(ui, "在线音乐", "");
            ui.horizontal_wrapped(|ui| {
                if ui.add(accent_button("音源库")).clicked() {
                    self.open_source_library();
                }
                self.online_source_management(ui);
            });
            self.online_source_progress(ui);
            if !self.waiting_providers {
                empty(ui, "还没有可用音源。请安装默认音源，或从音源库选择插件。");
            }
            return;
        };
        let profile = SourceKind::of(provider);
        let name = provider.name.clone();
        let accent = profile.accent(&provider.id);
        let surface = ui.visuals().window_fill.lerp_to_gamma(accent, 0.10);
        let settings = !provider.settings.is_empty();
        let account = provider.can_sign_in();
        let sources: Vec<_> = self
            .providers
            .iter()
            .map(|p| (p.name.clone(), p.version.clone()))
            .collect();
        Frame::new()
            .fill(surface)
            .stroke(Stroke::new(1.0_f32, PANEL.lerp_to_gamma(accent, 0.30)))
            .corner_radius(13)
            .inner_margin(Margin::same(13))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(profile.label())
                        .color(accent)
                        .size(13.0)
                        .strong(),
                );
                ui.add(egui::Label::new(RichText::new(name).size(27.0).strong()).truncate());
                ui.horizontal_wrapped(|ui| {
                    if account && ui.add(source_button("扫码登录", accent)).clicked() {
                        self.open_source_account(ui.ctx(), true);
                    }
                    egui::ComboBox::from_id_salt("provider")
                        .selected_text("切换音源")
                        .height(360.0)
                        .show_ui(ui, |ui| {
                            ui.visuals_mut().selection.bg_fill = PANEL.lerp_to_gamma(accent, 0.24);
                            for (index, (name, version)) in sources.iter().enumerate() {
                                if ui
                                    .selectable_label(selected == index, name)
                                    .on_hover_text(format!("插件版本 {version}"))
                                    .clicked()
                                {
                                    self.select_source(index, ui.ctx());
                                }
                            }
                        });
                    let library = if account {
                        egui::Button::new("音源库")
                    } else {
                        source_button("音源库", accent)
                    };
                    if ui.add(library).clicked() {
                        self.open_source_library();
                    }
                    ui.menu_button("音源管理", |ui| {
                        if account && ui.button("音源账户").clicked() {
                            self.open_source_account(ui.ctx(), false);
                            ui.close();
                        }
                        self.online_source_management(ui);
                        if settings && ui.button("音源设置").clicked() {
                            self.show_source_settings = !self.show_source_settings;
                            ui.close();
                        }
                    });
                });
            });
        if self.source != Some(selected) || self.page != Page::Online {
            return;
        }
        self.online_source_progress(ui);
        let provider = &self.providers[selected];
        let can_search = provider.can("search");
        let roam = provider.native_roamdial();
        let public_catalog = provider.is_public_catalog();
        let jamendo = provider.is_jamendo();
        let needs_configuration = provider.needs_configuration();
        if !needs_configuration
            && self.remote_request.is_none()
            && let Some(request) = profile.landing(provider)
        {
            self.load_catalog(ui.ctx(), request, 0);
        }
        let kugou_home = self.providers[selected].id == "kugou-lite"
            && matches!(self.remote_request, Some(OnlineRequest::Home));
        if !kugou_home && !needs_configuration {
            self.online_source_tabs(ui, accent);
        }
        if self.show_source_settings || needs_configuration {
            let provider = self.source.and_then(|i| self.providers.get(i)).cloned();
            if let Some(provider) = provider {
                for setting in &provider.settings {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(&setting.label);
                        let value = self
                            .setting_values
                            .entry(setting.key.clone())
                            .or_insert_with(|| {
                                provider.get_setting(&setting.key).unwrap_or_default()
                            });
                        let save = match setting.kind.as_str() {
                            "boolean" => {
                                let mut checked = value == "true";
                                let changed = ui.checkbox(&mut checked, "已启用").changed();
                                if changed {
                                    *value = checked.to_string();
                                }
                                changed
                            }
                            "select" if !setting.options.is_empty() => {
                                let current = setting
                                    .options
                                    .iter()
                                    .find(|item| item.value == *value)
                                    .map_or(value.as_str(), |item| item.label.as_str())
                                    .to_owned();
                                let mut changed = false;
                                egui::ComboBox::from_id_salt((&provider.id, &setting.key))
                                    .selected_text(current)
                                    .show_ui(ui, |ui| {
                                        for item in &setting.options {
                                            changed |= ui
                                                .selectable_value(
                                                    value,
                                                    item.value.clone(),
                                                    &item.label,
                                                )
                                                .changed();
                                        }
                                    });
                                changed
                            }
                            _ => {
                                ui.add(
                                    egui::TextEdit::singleline(value)
                                        .password(setting.kind == "password")
                                        .desired_width(190.0),
                                );
                                ui.button("保存").clicked()
                            }
                        };
                        if save {
                            let (provider, key, value) =
                                (provider.clone(), setting.key.clone(), value.clone());
                            self.send(ui.ctx(), move || {
                                Event::Setting(provider.set_setting(&key, &value))
                            });
                        }
                    });
                    if !setting.help.is_empty() {
                        ui.label(RichText::new(&setting.help).color(MUTED));
                    }
                    if setting.link.starts_with("https://") {
                        ui.hyperlink_to("打开帮助链接", &setting.link);
                    }
                }
            }
        }
        if needs_configuration {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if !self.remote_history.is_empty()
                && ui.button("返回").clicked()
                && let Some(previous) = self.remote_history.pop()
            {
                self.load_catalog(ui.ctx(), previous, 0);
            }
            if can_search {
                if !roam && (!public_catalog || jamendo) {
                    egui::ComboBox::from_id_salt("search-kind")
                        .selected_text(self.search_kind.label())
                        .show_ui(ui, |ui| {
                            for kind in CatalogKind::SEARCH_KINDS {
                                if jamendo
                                    && !matches!(kind, CatalogKind::Tracks | CatalogKind::Playlists)
                                {
                                    continue;
                                }
                                ui.selectable_value(&mut self.search_kind, kind, kind.label());
                            }
                        });
                }
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.remote_search)
                        .hint_text(if roam {
                            "电台名、地区或类型"
                        } else {
                            "名称或关键词"
                        })
                        .desired_width(190.0),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui
                    .add_enabled(
                        !self.waiting_search,
                        source_button(if roam { "搜电台" } else { "搜索" }, accent),
                    )
                    .clicked()
                    || enter
                {
                    self.search_online(ui.ctx(), false);
                }
            }
            if self.remote_more
                && ui
                    .add_enabled(!self.waiting_search, egui::Button::new("加载更多"))
                    .clicked()
            {
                self.search_online(ui.ctx(), true);
            }
            if self.waiting_search {
                ui.spinner();
            }
        });
        if !self.remote_title.is_empty()
            && !(matches!(self.remote_request, Some(OnlineRequest::Home))
                && self.remote_title == self.providers[selected].name)
        {
            ui.horizontal(|ui| {
                if let Some(cover) = &self.catalog_cover {
                    ui.add(
                        egui::Image::new(cover)
                            .fit_to_exact_size(vec2(46.0, 46.0))
                            .corner_radius(7),
                    );
                }
                ui.add(egui::Label::new(RichText::new(&self.remote_title).heading()).wrap());
            });
        }
        let play_list = self.can_play_online_list();
        if play_list || (jamendo && matches!(self.remote_request, Some(OnlineRequest::Open(_)))) {
            let play_all = ui
                .horizontal_wrapped(|ui| {
                    let clicked = play_list && ui.add(source_button("播放全部", accent)).clicked();
                    if let Some(OnlineRequest::Open(entry)) = &self.remote_request {
                        jamendo_link(ui, &self.providers[selected], entry.kind, &entry.id);
                    }
                    clicked
                })
                .inner;
            if play_all {
                self.play_online_list(ui.ctx(), None);
            }
        }
        if let Some(error) = self.remote_error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(error).color(ERROR));
                if ui.add(source_button("重试", accent)).clicked()
                    && let Some(request) = self.remote_request.clone()
                {
                    self.load_catalog(ui.ctx(), request, self.remote_next_offset);
                }
            });
        } else if self.remote_rows.is_empty()
            && self.remote_entries.is_empty()
            && !self.waiting_search
        {
            empty(
                ui,
                if self.remote_request.is_some() {
                    "这个页面没有可显示的内容。"
                } else if can_search {
                    "输入名称搜索这个音源。"
                } else {
                    "这个音源暂无可浏览的内容。"
                },
            );
        }
        if kugou_home && self.remote_error.is_none() && !self.waiting_search {
            self.kugou_discovery(ui, accent);
            return;
        }
        let collections = self.remote_entries.len();
        let columns = if matches!(profile, SourceKind::Music | SourceKind::Library)
            && self.remote_rows.is_empty()
            && !matches!(self.remote_request, Some(OnlineRequest::Search { .. }))
        {
            ((ui.available_width() / 220.0) as usize).clamp(1, 4)
        } else {
            1
        };
        let collection_rows = collections.div_ceil(columns);
        let row_height = if columns > 1 { 94.0 } else { 52.0 };
        egui::ScrollArea::vertical()
            .id_salt(("remote-tracks", self.search_ticket))
            .show_rows(
                ui,
                row_height,
                collection_rows + self.remote_rows.len(),
                |ui, range| {
                    for index in range {
                        if index < collection_rows && columns > 1 {
                            self.online_collection_cards(ui, index, columns, accent, surface);
                            continue;
                        }
                        if index < collection_rows {
                            let Some(entry) = self.remote_entries.get(index).cloned() else {
                                break;
                            };
                            let detail = if entry.description.is_empty() {
                                entry.kind.label().into()
                            } else {
                                format!(
                                    "{} · {}",
                                    entry.kind.label(),
                                    online_description(&entry.description)
                                )
                            };
                            ui.horizontal(|ui| {
                                source_mark(ui, entry.kind.label(), accent, surface);
                                ui.vertical(|ui| {
                                    let open = ui
                                        .add(
                                            egui::Button::new(RichText::new(&entry.name).strong())
                                                .frame(false)
                                                .truncate(),
                                        )
                                        .clicked();
                                    ui.horizontal(|ui| {
                                        jamendo_link(
                                            ui,
                                            &self.providers[selected],
                                            entry.kind,
                                            &entry.id,
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(detail).color(MUTED).size(12.0),
                                            )
                                            .truncate(),
                                        );
                                    });
                                    if open {
                                        self.browse_online(ui.ctx(), OnlineRequest::Open(entry));
                                    }
                                });
                            });
                            continue;
                        }
                        let track_index = index - collection_rows;
                        let Some(track) = self.remote_rows.get(track_index).cloned() else {
                            break;
                        };
                        let playable = !track.unavailable && !track.id.is_empty();
                        let active = self.active_remote.as_ref().is_some_and(|selection| {
                            selection.provider.id == self.providers[selected].id
                                && selection.track.id == track.id
                        });
                        let clicked = ui
                            .horizontal(|ui| {
                                let label = if active && self.waiting_track {
                                    "加载中"
                                } else if active
                                    && !self.player.is_paused()
                                    && !self.player.has_ended()
                                {
                                    "暂停"
                                } else {
                                    "播放"
                                };
                                let play = ui
                                    .add_enabled(
                                        playable,
                                        egui::Button::new(label).min_size(vec2(42.0, 30.0)),
                                    )
                                    .clicked();
                                if let Some(current) = &self.active_remote
                                    && playable
                                    && !current.radio
                                    && !matches!(profile, SourceKind::Radio)
                                {
                                    ui.menu_button("⋯", |ui| {
                                        if ui.button("下一首播放").clicked() {
                                            self.queue_online_next(track.clone());
                                            ui.close();
                                        }
                                    });
                                }
                                let mut play_title = false;
                                ui.vertical(|ui| {
                                    play_title = ui
                                        .add_enabled(
                                            playable,
                                            egui::Button::new(
                                                RichText::new(&track.title)
                                                    .strong()
                                                    .color(if active { accent } else { TEXT }),
                                            )
                                            .frame(false)
                                            .truncate(),
                                        )
                                        .clicked();
                                    let detail = [&track.artist, &track.album]
                                        .into_iter()
                                        .filter(|s| !s.is_empty())
                                        .map(String::as_str)
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                    ui.horizontal(|ui| {
                                        jamendo_link(
                                            ui,
                                            &self.providers[selected],
                                            CatalogKind::Tracks,
                                            &track.id,
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(detail).color(MUTED).size(12.0),
                                            )
                                            .truncate(),
                                        );
                                    });
                                });
                                play || play_title
                            })
                            .inner;
                        if clicked {
                            if active {
                                self.toggle_play(ui.ctx());
                            } else if play_list {
                                self.play_online_list(ui.ctx(), Some(track_index));
                            } else {
                                self.play_remote(ui.ctx(), track);
                            }
                        }
                    }
                },
            );
    }

    fn online_source_management(&mut self, ui: &mut Ui) {
        for (title, install_defaults) in [("安装默认音源", true), ("刷新", false)] {
            if ui
                .add_enabled(!self.waiting_providers, egui::Button::new(title))
                .clicked()
            {
                self.refresh_sources(ui.ctx(), install_defaults);
                ui.close();
            }
        }
    }

    fn online_source_progress(&self, ui: &mut Ui) {
        if self.waiting_providers {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在加载音源…");
            });
        }
    }

    fn online_source_tabs(&mut self, ui: &mut Ui, accent: Color32) {
        let Some(index) = self.source else { return };
        ui.horizontal_wrapped(|ui| {
            ui.visuals_mut().selection.bg_fill = PANEL.lerp_to_gamma(accent, 0.23);
            ui.visuals_mut().selection.stroke = Stroke::new(1.0_f32, accent);
            if self.providers[index].can("home")
                && ui.selectable_label(matches!(self.remote_request, Some(OnlineRequest::Home)), "首页").clicked()
            {
                self.browse_online(ui.ctx(), OnlineRequest::Home);
            }
            for (method, title, kind) in [
                ("stations", "电台", CatalogKind::Stations),
                ("shows", "播客", CatalogKind::Shows),
                ("playlists", "歌单", CatalogKind::Playlists),
                ("savedAlbums", "收藏专辑", CatalogKind::Albums),
                ("liked", "喜欢", CatalogKind::Tracks),
            ] {
                let active = matches!(self.remote_request, Some(OnlineRequest::List(current)) if current == kind);
                if self.providers[index].can(method) && ui.selectable_label(active, title).clicked() {
                    self.browse_online(ui.ctx(), OnlineRequest::List(kind));
                }
            }
        });
    }

    fn online_collection_cards(
        &mut self,
        ui: &mut Ui,
        row: usize,
        columns: usize,
        accent: Color32,
        surface: Color32,
    ) {
        let gap = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - (columns - 1) as f32 * gap) / columns as f32).floor();
        ui.horizontal_top(|ui| {
            for i in (row * columns)..((row + 1) * columns).min(self.remote_entries.len()) {
                let entry = self.remote_entries[i].clone();
                let open = ui
                    .allocate_ui_with_layout(
                        vec2(width, 94.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            Frame::new()
                                .fill(surface)
                                .corner_radius(8)
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width((width - 16.0).max(1.0));
                                    ui.label(
                                        RichText::new(entry.kind.label()).color(accent).size(11.0),
                                    );
                                    let title = ui.add(
                                        egui::Button::new(RichText::new(&entry.name).strong())
                                            .frame(false)
                                            .truncate(),
                                    );
                                    let description = online_description(&entry.description);
                                    if !description.is_empty() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(description).color(MUTED).size(12.0),
                                            )
                                            .truncate(),
                                        );
                                    }
                                    if let Some(provider) =
                                        self.source.and_then(|index| self.providers.get(index))
                                    {
                                        jamendo_link(ui, provider, entry.kind, &entry.id);
                                    }
                                    title.clicked()
                                })
                                .inner
                        },
                    )
                    .inner;
                if open {
                    self.browse_online(ui.ctx(), OnlineRequest::Open(entry));
                    break;
                }
            }
        });
    }

    fn track_display(&self) -> (String, String, u64) {
        if let Some(selection) = &self.active_remote {
            let track = &selection.track;
            (track.title.clone(), track.artist.clone(), track.duration_ms)
        } else if let Some(track) = self.current_track() {
            (track.title.clone(), track.artist.clone(), track.duration_ms)
        } else {
            ("选择歌曲开始播放".into(), String::new(), 0)
        }
    }

    fn now_playing(&mut self, ui: &mut Ui) {
        let (title, artist, _) = self.track_display();
        section_title(ui, &title, &artist);
        if let Some(selection) = &self.active_remote {
            jamendo_link(
                ui,
                &selection.provider,
                CatalogKind::Tracks,
                &selection.track.id,
            );
        }
        if (self.active_remote.is_some() || self.library.session.queue.current().is_some())
            && ui.button("打开播放队列").clicked()
        {
            self.page = Page::Queue;
        }
        let max = ui.available_width().min(208.0);
        ui.horizontal(|ui| {
            if let Some(cover) = &self.cover {
                ui.add(
                    egui::Image::new(cover)
                        .fit_to_exact_size(Vec2::splat(max))
                        .corner_radius(12),
                );
            } else {
                record_mark(ui, max, 1);
            }
        });
        ui.add_space(12.0);
        if self.lyrics.is_empty() {
            empty(ui, "这首歌曲没有可显示的歌词。");
            return;
        }
        let time = self.player.position().as_millis() as u64;
        let position = self
            .lyrics
            .partition_point(|line| line.at_ms <= time)
            .checked_sub(1);
        let focus = position.map(|index| (self.load_ticket, index));
        let follow = self.lyric_focus != focus;
        self.lyric_focus = focus;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (index, lyric) in self.lyrics.iter().enumerate() {
                let active = position == Some(index);
                let label = RichText::new(&lyric.text)
                    .size(if active { 21.0 } else { 17.0 })
                    .color(if active { ACCENT } else { MUTED });
                let line = ui.add(egui::Button::new(label).frame(false).wrap());
                if active && follow {
                    line.scroll_to_me(Some(Align::Center));
                }
                if line.clicked()
                    && let Err(error) = self.player.seek(Duration::from_millis(lyric.at_ms))
                {
                    self.error = true;
                    self.notice = error.to_string();
                }
                if !lyric.translation.is_empty() {
                    ui.label(RichText::new(&lyric.translation).color(MUTED).size(12.0));
                }
            }
        });
    }

    fn transport(&mut self, ui: &mut Ui, compact: bool) {
        let (title, artist, fallback_duration) = self.track_display();
        let duration = self
            .player
            .duration()
            .map_or(fallback_duration, |p| p.as_millis() as u64);
        let playback_position = if self.active_local.is_some() || self.active_remote.is_some() {
            self.player.position().as_millis() as u64
        } else {
            self.library.session.position_ms
        };
        let mut position = self.seek_preview.unwrap_or(playback_position);
        let seekable = duration > 0 && self.player.can_seek() && !self.waiting_track;
        ui.horizontal(|ui| {
            let time = egui::FontId::proportional(11.0);
            let total = clock(duration);
            let total_width = ui.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(total.clone(), time.clone(), MUTED)
                    .size()
                    .x
            });
            ui.label(
                RichText::new(clock(position))
                    .font(time.clone())
                    .color(MUTED),
            );
            ui.spacing_mut().slider_width =
                (ui.available_width() - total_width - ui.spacing().item_spacing.x).max(1.0);
            let response = ui.add_enabled(
                seekable,
                egui::Slider::new(&mut position, 0..=duration.max(1)).show_value(false),
            );
            if response.dragged() {
                self.seek_preview = Some(position);
            } else if (response.changed() || response.drag_stopped()) && seekable {
                self.seek_preview = None;
                if let Err(error) = self.player.seek(Duration::from_millis(position)) {
                    self.show_error(error.to_string());
                }
            }
            ui.label(RichText::new(total).font(time).color(MUTED));
        });
        ui.horizontal(|ui| {
            if let Some(cover) = &self.cover {
                ui.add(
                    egui::Image::new(cover)
                        .fit_to_exact_size(vec2(35.0, 35.0))
                        .corner_radius(5),
                );
            } else {
                record_mark(ui, 35.0, 1);
            }
            let width = if compact {
                let controls = 3.0 * (42.0 + ui.spacing().item_spacing.x);
                (ui.available_width() - controls).max(24.0)
            } else {
                (ui.available_width() * 0.32).clamp(110.0, 300.0)
            };
            ui.allocate_ui_with_layout(vec2(width, 38.0), Layout::top_down(Align::Min), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new(title).strong())
                            .frame(false)
                            .truncate(),
                    )
                    .clicked()
                {
                    self.page = Page::NowPlaying;
                }
                if !artist.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(artist).color(MUTED).size(11.0)).truncate(),
                    );
                }
            });
            if ui
                .add_enabled(
                    self.active_remote.is_none() || self.online_queue.can_step(),
                    egui::Button::new("⏮").min_size(vec2(30.0, 30.0)),
                )
                .on_hover_text("上一首")
                .clicked()
            {
                self.step(ui.ctx(), true, true);
            }
            let icon = if self.waiting_track {
                "…"
            } else if self.player.is_paused() || self.player.has_ended() {
                "▶"
            } else {
                "Ⅱ"
            };
            if ui
                .add_enabled(
                    !self.waiting_track,
                    source_button(icon, ui.visuals().selection.stroke.color),
                )
                .on_hover_text("播放 / 暂停")
                .clicked()
            {
                self.toggle_play(ui.ctx());
            }
            if ui
                .add_enabled(
                    self.active_remote.is_none() || self.online_queue.can_step(),
                    egui::Button::new("⏭").min_size(vec2(30.0, 30.0)),
                )
                .on_hover_text("下一首")
                .clicked()
            {
                self.step(ui.ctx(), false, true);
            }
            if !compact {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.play_modes(ui)
                });
            }
        });
        if compact && self.page == Page::Queue {
            ui.horizontal(|ui| self.play_modes(ui));
        }
    }

    fn play_modes(&mut self, ui: &mut Ui) {
        let mut volume = (self.library.session.volume * 100.0).round() as u32;
        ui.spacing_mut().slider_width = 71.0;
        if ui
            .add(egui::Slider::new(&mut volume, 0..=100).show_value(false))
            .on_hover_text("音量")
            .changed()
        {
            self.library.session.volume = volume as f32 / 100.0;
            self.player.set_volume(self.library.session.volume);
            self.persist();
        }
        let mode = match self.library.session.queue.repeat {
            Repeat::Off => "顺序",
            Repeat::All => "列表循环",
            Repeat::One => "单曲循环",
        };
        if ui.button(mode).clicked() {
            self.library.session.queue.repeat = self.library.session.queue.repeat.cycle();
            self.online_queue
                .set_repeat(self.library.session.queue.repeat);
            self.persist();
        }
        if ui
            .selectable_label(self.library.session.queue.shuffle(), "随机")
            .clicked()
        {
            self.library.session.queue.toggle_shuffle();
            self.online_queue
                .set_shuffle(self.library.session.queue.shuffle());
            self.persist();
        }
    }
}

pub(super) fn jamendo_link(
    ui: &mut Ui,
    provider: &crate::provider::Provider,
    kind: CatalogKind,
    id: &str,
) {
    if let Some(url) = provider.jamendo_page(kind, id) {
        ui.hyperlink_to("Jamendo 原站", url);
    }
}

fn nav_items() -> [(&'static str, Page); 7] {
    [
        ("本地歌曲", Page::Library),
        ("在线音乐", Page::Online),
        ("多音源联搜", Page::Federated),
        ("喜欢", Page::Favorites),
        ("最近播放", Page::Recent),
        ("专辑", Page::Albums),
        ("艺术家", Page::Artists),
    ]
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1_000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn section_title(ui: &mut Ui, title: &str, detail: &str) {
    ui.label(RichText::new(title).size(32.0).strong());
    if !detail.is_empty() {
        ui.label(RichText::new(detail).color(MUTED));
    }
    ui.add_space(13.0);
}

fn empty(ui: &mut Ui, text: &str) {
    ui.add_space(17.0);
    Frame::new()
        .fill(PANEL)
        .corner_radius(12)
        .inner_margin(Margin::same(17))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 4.0).max(1.0));
            ui.label(RichText::new(text).color(MUTED));
        });
}

pub(super) fn accent_button(label: &str) -> egui::Button<'_> {
    source_button(label, ACCENT)
}

fn source_button(label: &str, accent: Color32) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(BG).strong())
        .fill(accent)
        .corner_radius(8)
}

fn source_mark(ui: &mut Ui, label: &str, accent: Color32, surface: Color32) {
    Frame::new().fill(surface).corner_radius(7).show(ui, |ui| {
        ui.allocate_ui_with_layout(
            vec2(36.0, 36.0),
            Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| {
                ui.label(RichText::new(label).color(accent).size(11.0));
            },
        );
    });
}

fn online_description(source: &str) -> String {
    let plain = source
        .replace("<br>", " ")
        .replace("<br/>", " ")
        .replace("<br />", " ")
        .replace("<BR>", " ")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn record_mark(ui: &mut Ui, size: f32, index: usize) {
    let colors = [
        Color32::from_rgb(72, 115, 89),
        Color32::from_rgb(112, 108, 77),
        Color32::from_rgb(68, 96, 102),
    ];
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let color = colors[index % colors.len()];
    painter.rect_filled(rect, (size * 0.17).min(15.0), color);
    let center = rect.center();
    painter.circle_filled(center, size * 0.38, BG);
    for radius in [0.22, 0.29, 0.34] {
        painter.circle_stroke(center, size * radius, Stroke::new(0.8_f32, color));
    }
    painter.circle_filled(center, size * 0.13, ACCENT);
    painter.circle_filled(center, size * 0.035, BG);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Platform;

    fn text_bounds(shape: &egui::epaint::Shape, label: &str) -> Option<egui::Rect> {
        match shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == label => {
                Some(text.visual_bounding_rect())
            }
            egui::epaint::Shape::Vec(shapes) => {
                shapes.iter().find_map(|shape| text_bounds(shape, label))
            }
            _ => None,
        }
    }

    fn visible_text_center(frame: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        frame.shapes.iter().find_map(|clip| {
            let rect = text_bounds(&clip.shape, label)?;
            clip.clip_rect.contains_rect(rect).then(|| rect.center())
        })
    }

    #[test]
    fn switching_to_radio_opens_stations_and_hides_unsupported_search_at_phone_width() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let plugins = dir.path().join("plugins");
        for (id, name, script) in [
            (
                "qqmusic",
                "QQ 音乐",
                "export function search() { return { tracks: [] }; }",
            ),
            (
                "roamdial",
                "RoamDial 电台",
                "export function home() { return []; } export function stations() { return []; }",
            ),
        ] {
            let root = plugins.join(id);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("plugin.json"),
                serde_json::json!({"id": id, "name": name, "version": "1.0.0", "main": "index.js"})
                    .to_string(),
            )
            .unwrap();
            std::fs::write(root.join("index.js"), script).unwrap();
        }
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.providers = crate::provider::Provider::discover(&plugins).unwrap();
        app.page = Page::Online;
        let music = app
            .providers
            .iter()
            .position(|p| p.id == "qqmusic")
            .unwrap();
        let radio = app
            .providers
            .iter()
            .position(|p| p.id == "roamdial")
            .unwrap();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(320.0, 640.0),
            )),
            ..Default::default()
        };
        app.select_source(music, &ctx);
        let music_frame = ctx.run(input(), |ctx| app.render(ctx));
        let music_background = ctx.style().visuals.panel_fill;
        let music_navigation = ctx.style().visuals.window_fill;
        assert!(visible_text_center(&music_frame, "搜索").is_some());
        app.remote_request = Some(OnlineRequest::Home);
        app.remote_entries = ["歌单甲", "歌单乙"]
            .into_iter()
            .map(|name| crate::provider::CatalogEntry {
                id: name.into(),
                name: name.into(),
                description: "首行<br><br>次行".into(),
                image_url: String::new(),
                kind: CatalogKind::Playlists,
            })
            .collect();
        let wide = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1100.0, 700.0),
                )),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        let first = visible_text_center(&wide, "歌单甲").expect("first playlist card");
        let second = visible_text_center(&wide, "歌单乙").expect("second playlist card");
        assert!(second.x > first.x + 100.0 && (second.y - first.y).abs() < 2.0);
        assert!(visible_text_center(&wide, "首行 次行").is_some());
        app.remote_search = "上一个音源的搜索".into();
        app.select_source(radio, &ctx);
        assert!(matches!(
            app.remote_request,
            Some(OnlineRequest::List(CatalogKind::Stations))
        ));
        let radio_frame = ctx.run(input(), |ctx| app.render(ctx));
        assert_ne!(music_background, ctx.style().visuals.panel_fill);
        assert_ne!(music_navigation, ctx.style().visuals.window_fill);
        assert!(visible_text_center(&radio_frame, "RoamDial 电台").is_some());
        assert!(visible_text_center(&radio_frame, "音源管理").is_some());
        assert!(visible_text_center(&radio_frame, "搜索").is_none());
    }

    #[test]
    fn kugou_home_has_separate_discovery_account_and_playlist_sections() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins/kugou-lite");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("plugin.json"),
            br#"{"id":"kugou-lite","name":"Kugou","version":"1.0.0","main":"index.js"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("index.js"),
            b"export function home() { return {}; }",
        )
        .unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.providers = crate::provider::Provider::discover(&dir.path().join("plugins")).unwrap();
        app.source = Some(0);
        app.page = Page::Online;
        app.remote_request = Some(OnlineRequest::Home);
        app.remote_entries = [
            ("daily", "每日推荐", CatalogKind::Browse),
            ("test", "精选测试歌单", CatalogKind::Playlists),
        ]
        .into_iter()
        .map(|(id, name, kind)| crate::provider::CatalogEntry {
            id: id.into(),
            name: name.into(),
            kind,
            description: String::new(),
            image_url: String::new(),
        })
        .collect();
        let frame = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1050.0, 750.0),
                )),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        for label in [
            "发现音乐",
            "个人曲库",
            "每日推荐",
            "推荐歌单",
            "精选测试歌单",
        ] {
            assert!(
                visible_text_center(&frame, label).is_some(),
                "missing {label}"
            );
        }
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn mobile_source_toolbar_starts_qr_sign_in_with_one_click() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins/kugou-lite");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("plugin.json"),
            br#"{"id":"kugou-lite","name":"Fixture","version":"1.0.0","main":"index.js"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("index.js"),
            br#"
                export function account() { return null; }
                export function signOut() {}
                export async function signIn() {
                    host.signInPrompt({qr: "https://example.invalid/test", text: "Scan fixture"});
                    await new Promise(resolve => setTimeout(resolve, 60000));
                }
            "#,
        )
        .unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        let providers = crate::provider::Provider::discover(&dir.path().join("plugins")).unwrap();
        app.replace_providers(providers);
        app.page = Page::Online;
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(320.0, 640.0),
            )),
            events,
            ..Default::default()
        };
        let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
        let button = visible_text_center(&frame, "扫码登录").expect("扫码入口应该始终可见");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ctx.run(
            input(vec![egui::Event::PointerMoved(button), pointer(true)]),
            |ctx| app.render(ctx),
        );
        let _ = ctx.run(input(vec![pointer(false)]), |ctx| app.render(ctx));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            app.receive(&ctx);
            let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
            if visible_text_center(&frame, "Scan fixture").is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "点一次应直接显示扫码提示"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        app.close_source_account();
    }

    #[test]
    fn playback_notice_distinguishes_sign_in_from_track_restrictions() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();

        app.show_playback_error(
            "signIn: Error: 请先扫码登录 QQ 音乐 (native)\n  at stream (unknown at :14494:7)",
        );
        assert_eq!(app.notice, "请先登录此音源，然后重新播放。");
        assert!(app.offer_playback_login);

        app.show_playback_error("unavailable: Error: 酷狗不给播放这首：需要 VIP 或没有版权 (native)\n  at stream (unknown at :1848:13)");
        assert!(app.notice.contains("可能需要 VIP"));
        assert!(!app.notice.contains("unknown"));
        assert!(!app.offer_playback_login);
    }

    #[test]
    fn jamendo_shows_its_first_use_setup_at_phone_width() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.replace_providers(Vec::new());
        let jamendo = app
            .providers
            .iter()
            .position(crate::provider::Provider::is_jamendo)
            .unwrap();
        app.page = Page::Online;
        app.select_source(jamendo, &ctx);
        assert!(app.remote_request.is_none());
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(320.0, 640.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input(), |ctx| app.render(ctx));
        let frame = ctx.run(input(), |ctx| app.render(ctx));
        assert!(visible_text_center(&frame, "Jamendo Client ID").is_some());
        assert!(visible_text_center(&frame, "保存").is_some());
        assert!(app.remote_request.is_none());
    }

    #[test]
    fn online_playlist_play_all_starts_and_steps_through_playable_tracks() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        let root = dir.path().join("plugins");
        let plugin = root.join("queue-fixture");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(
            plugin.join("plugin.json"),
            br#"{"id":"queue-fixture","name":"Queue fixture","version":"1.0.0","main":"index.js"}"#,
        )
        .unwrap();
        std::fs::write(
            plugin.join("index.js"),
            br#"export function stream() { throw new Error("fixture"); }"#,
        )
        .unwrap();
        app.providers = crate::provider::Provider::discover(&root).unwrap();
        app.source = Some(0);
        app.page = Page::Online;
        app.remote_title = "测试歌单".into();
        app.remote_request = Some(OnlineRequest::Open(crate::provider::CatalogEntry {
            id: "playlist".into(),
            name: app.remote_title.clone(),
            kind: CatalogKind::Playlists,
            description: String::new(),
            image_url: String::new(),
        }));
        app.remote_rows = ["first", "unavailable", "last"]
            .into_iter()
            .map(|id| crate::provider::RemoteTrack {
                id: id.into(),
                title: id.into(),
                unavailable: id == "unavailable",
                ..Default::default()
            })
            .collect();
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(320.0, 640.0),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input(vec![]), |ctx| app.render(ctx));
        let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
        let pos = visible_text_center(&frame, "播放全部").expect("在线歌单需提供播放全部入口");
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ctx.run(
            input(vec![egui::Event::PointerMoved(pos), click(true)]),
            |ctx| app.render(ctx),
        );
        let _ = ctx.run(input(vec![click(false)]), |ctx| app.render(ctx));
        assert_eq!(app.active_remote.as_ref().unwrap().track.id, "first");
        app.step(&ctx, false, false);
        assert_eq!(app.active_remote.as_ref().unwrap().track.id, "last");
        app.step(&ctx, true, true);
        assert_eq!(app.active_remote.as_ref().unwrap().track.id, "first");
        app.page = Page::Queue;
        let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
        assert!(visible_text_center(&frame, "last").is_some());
    }

    #[test]
    fn narrow_navigation_shows_multi_source_search() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(320.0, 640.0),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input(vec![]), |ctx| app.render(ctx));
        let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
        let pos = visible_text_center(&frame, "多音源联搜").expect("联搜导航应完整显示");
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ctx.run(
            input(vec![egui::Event::PointerMoved(pos), click(true)]),
            |ctx| app.render(ctx),
        );
        let frame = ctx.run(input(vec![click(false)]), |ctx| app.render(ctx));
        assert!(app.page == Page::Federated);
        assert!(visible_text_center(&frame, "联搜").is_some());
    }

    #[test]
    fn online_music_explains_source_loading_without_an_empty_picker() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.page = Page::Online;
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(680.0, 580.0),
            )),
            ..Default::default()
        };

        app.waiting_providers = true;
        let loading = ctx.run(input(), |ctx| app.render(ctx));
        assert!(visible_text_center(&loading, "正在加载音源…").is_some());
        assert!(visible_text_center(&loading, "选择音源").is_none());

        app.waiting_providers = false;
        let empty = ctx.run(input(), |ctx| app.render(ctx));
        assert!(visible_text_center(&empty, "安装默认音源").is_some());
        assert!(visible_text_center(&empty, "选择音源").is_none());
    }

    #[test]
    fn online_music_opens_the_source_library_at_phone_width() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.page = Page::Online;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 640.0));
        let input = |events| egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
        let button =
            visible_text_center(&frame, "音源库").expect("source library entry is visible");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ctx.run(
            input(vec![egui::Event::PointerMoved(button), pointer(true)]),
            |ctx| app.render(ctx),
        );
        let opened = ctx.run(input(vec![pointer(false)]), |ctx| app.render(ctx));
        let settled = ctx.run(input(vec![]), |ctx| app.render(ctx));
        for label in ["返回在线音乐", "音乐", "电台与播客", "私有曲库"] {
            assert!(
                visible_text_center(&opened, label).is_some()
                    || visible_text_center(&settled, label).is_some(),
                "missing {label}"
            );
        }
    }

    #[test]
    fn update_channels_are_distinct_from_the_check_action_at_phone_width() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.page = Page::Update;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 640.0));
        let input = |events| egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
        for label in [
            "更新渠道",
            "私有渠道",
            "用本机设备授权检查管理员发布的版本。",
            "检查更新",
        ] {
            assert!(
                visible_text_center(&frame, label).is_some(),
                "missing {label}"
            );
        }
        let public = visible_text_center(&frame, "公开渠道").expect("public channel is visible");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: public,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ctx.run(
            input(vec![egui::Event::PointerMoved(public), pointer(true)]),
            |ctx| app.render(ctx),
        );
        let updated = ctx.run(input(vec![pointer(false)]), |ctx| app.render(ctx));
        for label in ["检查 GitHub 上公开发布的版本。", "检查更新", "版本历史"] {
            assert!(
                visible_text_center(&updated, label).is_some(),
                "missing {label}"
            );
        }
        assert!(visible_text_center(&updated, "用本机设备授权检查管理员发布的版本。").is_none());
    }

    #[test]
    fn update_button_opens_the_update_page_on_a_narrow_screen() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 640.0));
        let input = |events| egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let frame = ctx.run(input(vec![]), |ctx| app.render(ctx));
        let button = frame
            .shapes
            .iter()
            .find_map(|clip| {
                let rect = text_bounds(&clip.shape, concat!("更新 v", env!("CARGO_PKG_VERSION")))?;
                assert!(clip.clip_rect.contains_rect(rect));
                Some(rect.center())
            })
            .expect("update control is visible");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ctx.run(
            input(vec![egui::Event::PointerMoved(button), pointer(true)]),
            |ctx| {
                app.render(ctx);
            },
        );
        let _ = ctx.run(input(vec![pointer(false)]), |ctx| app.render(ctx));
        assert_eq!(app.page, Page::Update);
    }
}
