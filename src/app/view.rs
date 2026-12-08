use std::collections::BTreeMap;
use std::time::Duration;

use eframe::egui::{
    self, Align, Color32, Context, Frame, Layout, Margin, RichText, Stroke, Ui, Vec2, vec2,
};

use super::{CatalogKind, Event, MusicApp, OnlineRequest, Page, Repeat};

const BG: Color32 = Color32::from_rgb(16, 22, 21);
const PANEL: Color32 = Color32::from_rgb(22, 30, 28);
const SURFACE: Color32 = Color32::from_rgb(32, 43, 39);
const EDGE: Color32 = Color32::from_rgb(53, 67, 61);
const TEXT: Color32 = Color32::from_rgb(241, 245, 237);
const MUTED: Color32 = Color32::from_rgb(157, 176, 163);
const ACCENT: Color32 = Color32::from_rgb(195, 235, 155);
const ERROR: Color32 = Color32::from_rgb(253, 169, 151);

pub(super) fn style(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = PANEL;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = Color32::from_rgb(63, 92, 64);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.widgets.inactive.bg_fill = SURFACE;
    style.visuals.widgets.inactive.weak_bg_fill = SURFACE;
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(53, 74, 59);
    style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(53, 74, 59);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(66, 92, 70);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, ACCENT);
    style.spacing.item_spacing = vec2(9.0, 8.0);
    style.spacing.button_padding = vec2(12.0, 7.0);
    style.spacing.interact_size.y = 34.0;
    ctx.set_style_of(egui::Theme::Dark, style);
}

impl MusicApp {
    pub(super) fn render(&mut self, ctx: &Context) {
        let compact = ctx.content_rect().width() < 680.0;
        egui::TopBottomPanel::top("header")
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(19, 11)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    record_mark(ui, 26.0, 0);
                    ui.label(
                        RichText::new("MyGo Music")
                            .size(if compact { 19.0 } else { 23.0 })
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.nav(ui, concat!("v", env!("CARGO_PKG_VERSION")), Page::Update);
                        self.nav(ui, "队列", Page::Queue);
                        self.nav(ui, "正在播放", Page::NowPlaying);
                    });
                });
                if compact {
                    egui::ScrollArea::horizontal()
                        .id_salt("compact-nav")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for (label, page) in nav_items() {
                                    self.nav(ui, label, page);
                                }
                                for (id, name) in self.playlists() {
                                    self.nav(ui, &name, Page::Playlist(id));
                                }
                                if ui.button("＋ 歌单").clicked() {
                                    self.show_list_form = !self.show_list_form;
                                }
                            });
                        });
                    self.playlist_form(ui);
                }
            });
        egui::TopBottomPanel::bottom("transport")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, EDGE))
                    .inner_margin(Margin::symmetric(15, 8)),
            )
            .show(ctx, |ui| self.transport(ui, compact));
        if !compact {
            egui::SidePanel::left("navigation")
                .exact_width(181.0)
                .resizable(false)
                .frame(Frame::new().fill(PANEL).inner_margin(Margin::same(15)))
                .show(ctx, |ui| {
                    ui.label(RichText::new("音乐库").color(MUTED).size(13.0));
                    ui.add_space(3.0);
                    for (label, page) in nav_items() {
                        self.nav(ui, label, page);
                    }
                    ui.add_space(20.0);
                    ui.horizontal(|ui| {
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
                    .fill(BG)
                    .inner_margin(Margin::symmetric(if compact { 13 } else { 25 }, 17)),
            )
            .show(ctx, |ui| {
                if !self.notice.is_empty() {
                    ui.horizontal(|ui| {
                        if ui.small_button("×").on_hover_text("关闭提示").clicked() {
                            self.notice.clear();
                        }
                        ui.label(RichText::new(&self.notice).color(if self.error {
                            ERROR
                        } else {
                            ACCENT
                        }));
                    });
                }
                let page = self.page.clone();
                match page {
                    Page::Online => self.online_view(ui),
                    Page::NowPlaying => self.now_playing(ui),
                    Page::Queue => self.queue_view(ui),
                    Page::Update => self.update_view(ui),
                    Page::Albums => self.groups(ui, true),
                    Page::Artists => self.groups(ui, false),
                    page => self.catalog(ui, page),
                }
            });
    }

    fn nav(&mut self, ui: &mut Ui, label: &str, page: Page) {
        let selected = self.page == page;
        if ui
            .add(egui::Button::selectable(
                selected,
                RichText::new(label).color(if selected { ACCENT } else { TEXT }),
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
        section_title(ui, "在线音乐", "音源");
        ui.horizontal_wrapped(|ui| {
            let selected = self
                .source
                .and_then(|i| self.providers.get(i))
                .map_or("选择音源", |p| p.name.as_str())
                .to_owned();
            let sources: Vec<_> = self
                .providers
                .iter()
                .map(|p| format!("{} · {}", p.name, p.version))
                .collect();
            egui::ComboBox::from_id_salt("provider")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for (index, name) in sources.iter().enumerate() {
                        if ui
                            .selectable_label(self.source == Some(index), name)
                            .clicked()
                        {
                            self.select_source(index, ui.ctx());
                        }
                    }
                });
            if ui
                .add_enabled(!self.waiting_providers, egui::Button::new("安装默认音源"))
                .clicked()
            {
                self.refresh_sources(ui.ctx(), true);
            }
            if ui
                .add_enabled(!self.waiting_providers, egui::Button::new("刷新"))
                .clicked()
            {
                self.refresh_sources(ui.ctx(), false);
            }
            if let Some(index) = self.source {
                if !self.providers[index].settings.is_empty() && ui.button("音源设置").clicked()
                {
                    self.show_source_settings = !self.show_source_settings;
                }
                if self.providers[index].can("home") && ui.button("音源首页").clicked() {
                    self.browse_online(ui.ctx(), OnlineRequest::Home);
                }
                for (method, title, kind) in [
                    ("stations", "电台", CatalogKind::Stations),
                    ("playlists", "歌单", CatalogKind::Playlists),
                    ("shows", "播客", CatalogKind::Shows),
                    ("savedAlbums", "收藏专辑", CatalogKind::Albums),
                    ("liked", "喜欢", CatalogKind::Tracks),
                ] {
                    if self.providers[index].can(method) && ui.button(title).clicked() {
                        self.browse_online(ui.ctx(), OnlineRequest::List(kind));
                    }
                }
            }
        });
        if self.waiting_providers {
            ui.spinner();
        }
        if self.source.is_none() {
            empty(ui, "安装默认音源后，可以搜索并播放该音源公开的曲目。");
            return;
        }
        if self.show_source_settings {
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
        ui.horizontal_wrapped(|ui| {
            if !self.remote_history.is_empty()
                && ui.button("返回").clicked()
                && let Some(previous) = self.remote_history.pop()
            {
                self.load_catalog(ui.ctx(), previous, 0);
            }
            egui::ComboBox::from_id_salt("search-kind")
                .selected_text(self.search_kind.label())
                .show_ui(ui, |ui| {
                    for kind in CatalogKind::SEARCH_KINDS {
                        ui.selectable_value(&mut self.search_kind, kind, kind.label());
                    }
                });
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.remote_search)
                    .hint_text("名称或关键词")
                    .desired_width(190.0),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui
                .add_enabled(!self.waiting_search, accent_button("搜索"))
                .clicked()
                || enter
            {
                self.search_online(ui.ctx(), false);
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
        if !self.remote_title.is_empty() {
            ui.horizontal(|ui| {
                if let Some(cover) = &self.catalog_cover {
                    ui.add(
                        egui::Image::new(cover)
                            .fit_to_exact_size(vec2(46.0, 46.0))
                            .corner_radius(7),
                    );
                }
                ui.heading(&self.remote_title);
            });
        }
        if self.remote_rows.is_empty() && self.remote_entries.is_empty() && !self.waiting_search {
            empty(
                ui,
                if self.remote_request.is_some() {
                    "这个页面没有可显示的内容。"
                } else {
                    "输入名称搜索，或打开音源首页。"
                },
            );
        }
        let collections = self.remote_entries.len();
        egui::ScrollArea::vertical()
            .id_salt(("remote-tracks", self.search_ticket))
            .show_rows(
                ui,
                52.0,
                collections + self.remote_rows.len(),
                |ui, range| {
                    for index in range {
                        if index < collections {
                            let Some(entry) = self.remote_entries.get(index).cloned() else {
                                break;
                            };
                            let detail = if entry.description.is_empty() {
                                entry.kind.label().into()
                            } else {
                                format!("{} · {}", entry.kind.label(), entry.description)
                            };
                            ui.horizontal(|ui| {
                                record_mark(ui, 37.0, index);
                                ui.vertical(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new(&entry.name).strong())
                                                .frame(false)
                                                .truncate(),
                                        )
                                        .clicked()
                                    {
                                        self.browse_online(ui.ctx(), OnlineRequest::Open(entry));
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(detail).color(MUTED).size(12.0),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                            continue;
                        }
                        let Some(track) = self.remote_rows.get(index - collections).cloned() else {
                            break;
                        };
                        ui.horizontal(|ui| {
                            record_mark(ui, 37.0, index);
                            ui.vertical(|ui| {
                                if ui
                                    .add_enabled(
                                        !track.unavailable,
                                        egui::Button::new(RichText::new(&track.title).strong())
                                            .frame(false)
                                            .truncate(),
                                    )
                                    .clicked()
                                {
                                    self.play_remote(ui.ctx(), track.clone());
                                }
                                let detail = [&track.artist, &track.album]
                                    .into_iter()
                                    .filter(|s| !s.is_empty())
                                    .map(String::as_str)
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                ui.add(
                                    egui::Label::new(RichText::new(detail).color(MUTED).size(12.0))
                                        .truncate(),
                                );
                            });
                        });
                    }
                },
            );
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
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (index, lyric) in self.lyrics.iter().enumerate() {
                let active = position == Some(index);
                let label = RichText::new(&lyric.text)
                    .size(if active { 21.0 } else { 17.0 })
                    .color(if active { ACCENT } else { MUTED });
                if ui
                    .add(egui::Button::new(label).frame(false).wrap())
                    .clicked()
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
            ui.label(RichText::new(clock(position)).size(11.0).color(MUTED));
            ui.spacing_mut().slider_width = (ui.available_width() - 52.0).max(45.0);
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
            ui.label(RichText::new(clock(duration)).size(11.0).color(MUTED));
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
                (ui.available_width() - 112.0).max(40.0)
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
                    self.active_remote.is_none(),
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
                .add_enabled(!self.waiting_track, accent_button(icon))
                .on_hover_text("播放 / 暂停")
                .clicked()
            {
                self.toggle_play(ui.ctx());
            }
            if ui
                .add_enabled(
                    self.active_remote.is_none(),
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
            self.persist();
        }
        if ui
            .selectable_label(self.library.session.queue.shuffle(), "随机")
            .clicked()
        {
            self.library.session.queue.toggle_shuffle();
            self.persist();
        }
    }
}

fn nav_items() -> [(&'static str, Page); 6] {
    [
        ("本地歌曲", Page::Library),
        ("在线音乐", Page::Online),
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

fn accent_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(BG).strong())
        .fill(ACCENT)
        .corner_radius(8)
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
