mod licenses;
mod updates;
mod view;

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::audio::{AudioPlayer, ProgressiveSource};
use crate::model::{Library, LyricLine, Repeat, Track, build_lyrics};
use crate::platform::{self, Platform};
use crate::provider::{Catalog, CatalogEntry, CatalogKind, Provider, RemoteTrack, Stream};
use anyhow::{Context, Result, bail};
use eframe::egui;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Page {
    Library,
    Favorites,
    Recent,
    Albums,
    Artists,
    Album(String),
    Artist(String),
    Playlist(String),
    Online,
    NowPlaying,
    Queue,
    Update,
}

enum Event {
    Providers(Vec<Provider>, Vec<String>),
    Catalog(u64, Result<Catalog, String>),
    CatalogCover(u64, Option<Vec<u8>>),
    RemoteAudio(u64, Result<RemoteAudio>),
    RemoteDetails(u64, Vec<LyricLine>, Option<Vec<u8>>),
    Import(Result<Vec<PathBuf>>),
    Setting(Result<(), String>),
    Update(Box<updates::UpdateEvent>),
    License(Box<licenses::LicenseEvent>),
}

enum RemoteAudio {
    File {
        path: PathBuf,
        cache: Option<tempfile::NamedTempFile>,
    },
    Stream(ProgressiveSource),
}

#[derive(Clone)]
struct RemoteSelection {
    provider: Provider,
    track: RemoteTrack,
    radio: bool,
}

#[derive(Clone)]
enum OnlineRequest {
    Home,
    Search { query: String, kind: CatalogKind },
    List(CatalogKind),
    Open(CatalogEntry),
}

impl OnlineRequest {
    fn fetch(&self, provider: &Provider, offset: usize) -> Result<Catalog, String> {
        match self {
            Self::Home => provider.catalog_home(),
            Self::Search { query, kind } => provider.catalog_search(query, *kind, offset),
            Self::List(kind) => provider.catalog_list(*kind, offset),
            Self::Open(entry) => provider.catalog_open(entry, offset),
        }
    }
}

pub(super) struct MusicApp {
    platform: Platform,
    data_dir: PathBuf,
    library: Library,
    player: AudioPlayer,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    page: Page,
    search: String,
    path: String,
    playlist_name: String,
    show_list_form: bool,
    rename_list: Option<(String, String)>,
    show_folders: bool,
    show_path: bool,
    seek_preview: Option<u64>,
    notice: String,
    error: bool,
    cover: Option<egui::TextureHandle>,
    lyrics: Vec<LyricLine>,
    active_local: Option<String>,
    saved_at: Instant,
    providers: Vec<Provider>,
    source: Option<usize>,
    remote_search: String,
    search_kind: CatalogKind,
    remote_request: Option<OnlineRequest>,
    remote_history: Vec<OnlineRequest>,
    remote_title: String,
    catalog_cover: Option<egui::TextureHandle>,
    remote_rows: Vec<RemoteTrack>,
    remote_entries: Vec<CatalogEntry>,
    remote_more: bool,
    remote_next_offset: usize,
    search_ticket: u64,
    load_ticket: u64,
    waiting_search: bool,
    waiting_providers: bool,
    waiting_track: bool,
    importing: bool,
    show_source_settings: bool,
    setting_values: std::collections::BTreeMap<String, String>,
    active_remote: Option<RemoteSelection>,
    remote_file: Option<tempfile::NamedTempFile>,
    updates: updates::UpdatePanel,
    license: licenses::LicensePanel,
    #[cfg(target_os = "windows")]
    rendered: bool,
}

impl MusicApp {
    pub(super) fn new(cc: &eframe::CreationContext<'_>, platform: Platform) -> Result<Self> {
        let data_dir = platform.data_dir()?;
        let library = Library::open(&data_dir)?;
        let mut player = AudioPlayer::default();
        player.set_volume(library.session.volume);
        platform::install_fonts(&cc.egui_ctx);
        view::style(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            platform,
            data_dir,
            library,
            player,
            tx,
            rx,
            page: Page::Library,
            search: String::new(),
            path: String::new(),
            playlist_name: String::new(),
            show_list_form: false,
            rename_list: None,
            show_folders: false,
            show_path: false,
            seek_preview: None,
            notice: String::new(),
            error: false,
            cover: None,
            lyrics: Vec::new(),
            active_local: None,
            saved_at: Instant::now(),
            providers: Vec::new(),
            source: None,
            remote_search: String::new(),
            search_kind: CatalogKind::Tracks,
            remote_request: None,
            remote_history: Vec::new(),
            remote_title: String::new(),
            catalog_cover: None,
            remote_rows: Vec::new(),
            remote_entries: Vec::new(),
            remote_more: false,
            remote_next_offset: 0,
            search_ticket: 0,
            load_ticket: 0,
            waiting_search: false,
            waiting_providers: false,
            waiting_track: false,
            importing: false,
            show_source_settings: false,
            setting_values: Default::default(),
            active_remote: None,
            remote_file: None,
            updates: updates::UpdatePanel::default(),
            license: licenses::LicensePanel::default(),
            #[cfg(target_os = "windows")]
            rendered: false,
        };
        app.refresh_sources(&cc.egui_ctx, cfg!(target_os = "android"));
        Ok(app)
    }

    fn send(&self, ctx: &egui::Context, task: impl FnOnce() -> Event + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(task());
            ctx.request_repaint();
        });
    }

    fn refresh_sources(&mut self, ctx: &egui::Context, starters: bool) {
        self.waiting_providers = true;
        let root = self.data_dir.join("plugins");
        self.send(ctx, move || {
            let mut messages = if starters {
                Provider::install_starters(&root)
            } else {
                vec![]
            };
            let providers = Provider::discover(&root).unwrap_or_else(|error| {
                messages.push(error);
                Vec::new()
            });
            Event::Providers(providers, messages)
        });
    }

    fn import_picker(&mut self, ctx: &egui::Context, folder: bool) {
        self.importing = true;
        let platform = self.platform.clone();
        let dir = self.data_dir.clone();
        self.send(ctx, move || Event::Import(platform.import(folder, &dir)));
    }

    fn add_paths(&mut self, paths: &[PathBuf]) {
        let report = self.library.add_paths(paths);
        self.message(format!("已导入 {} 首歌曲", report.added));
        if !report.errors.is_empty() {
            self.show_error(format!(
                "已导入 {} 首歌曲。{}",
                report.added,
                report.errors.join("  ")
            ));
        }
        self.persist();
    }

    fn select_source(&mut self, index: usize, ctx: &egui::Context) {
        self.source = Some(index);
        self.setting_values.clear();
        self.show_source_settings = false;
        self.remote_rows.clear();
        self.remote_entries.clear();
        self.remote_title.clear();
        self.catalog_cover = None;
        self.remote_request = None;
        self.remote_history.clear();
        self.remote_more = false;
        self.search_ticket += 1;
        self.waiting_search = false;
        if !self.remote_search.trim().is_empty() {
            self.search_online(ctx, false);
        } else if self.providers[index].can("home") {
            self.load_catalog(ctx, OnlineRequest::Home, 0);
        } else if self.providers[index].can("stations") {
            self.load_catalog(ctx, OnlineRequest::List(CatalogKind::Stations), 0);
        }
    }

    fn search_online(&mut self, ctx: &egui::Context, append: bool) {
        if append {
            if let Some(request) = self.remote_request.clone() {
                self.load_catalog(ctx, request, self.remote_next_offset);
            }
            return;
        }
        let query = self.remote_search.trim().to_owned();
        if query.is_empty() {
            if self
                .source
                .and_then(|i| self.providers.get(i))
                .is_some_and(|p| p.can("home"))
            {
                self.browse_online(ctx, OnlineRequest::Home);
            }
        } else {
            self.browse_online(
                ctx,
                OnlineRequest::Search {
                    query,
                    kind: self.search_kind,
                },
            );
        }
    }

    fn browse_online(&mut self, ctx: &egui::Context, request: OnlineRequest) {
        if let Some(current) = self.remote_request.take() {
            if self.remote_history.len() == 24 {
                self.remote_history.remove(0);
            }
            self.remote_history.push(current);
        }
        self.load_catalog(ctx, request, 0);
    }

    fn load_catalog(&mut self, ctx: &egui::Context, request: OnlineRequest, offset: usize) {
        let Some(provider) = self.source.and_then(|i| self.providers.get(i)).cloned() else {
            return;
        };
        if offset == 0 {
            self.remote_rows.clear();
            self.remote_entries.clear();
            self.remote_title.clear();
            self.catalog_cover = None;
            self.remote_more = false;
        }
        self.search_ticket += 1;
        self.waiting_search = true;
        self.remote_request = Some(request.clone());
        let ticket = self.search_ticket;
        if offset == 0
            && let OnlineRequest::Open(entry) = &request
            && !entry.image_url.is_empty()
        {
            let image = entry.image_url.clone();
            let source = provider.clone();
            self.send(ctx, move || {
                Event::CatalogCover(ticket, source.cover(&image).ok())
            });
        }
        self.send(ctx, move || {
            Event::Catalog(ticket, request.fetch(&provider, offset))
        });
    }

    fn play_remote(&mut self, ctx: &egui::Context, track: RemoteTrack) {
        let Some(provider) = self.source.and_then(|i| self.providers.get(i)).cloned() else {
            return;
        };
        let radio = matches!(&self.remote_request, Some(OnlineRequest::Open(entry)) if entry.kind == CatalogKind::Stations);
        self.play_from_source(
            ctx,
            RemoteSelection {
                provider,
                track,
                radio,
            },
        );
    }

    fn play_from_source(&mut self, ctx: &egui::Context, selection: RemoteSelection) {
        if selection.track.unavailable {
            self.show_error("该音源标记这首歌曲不可播放");
            return;
        }
        self.persist();
        self.seek_preview = None;
        self.load_ticket += 1;
        let ticket = self.load_ticket;
        self.player.stop();
        self.active_local = None;
        self.active_remote = Some(selection.clone());
        self.remote_file = None;
        self.lyrics.clear();
        self.cover = None;
        self.waiting_track = true;
        let dir = self.data_dir.join("cache");
        let details_provider = selection.provider.clone();
        let details_track = selection.track.clone();
        self.send(ctx, move || {
            let result = (|| -> Result<RemoteAudio> {
                let stream = selection
                    .provider
                    .stream(&selection.track.id, "high")
                    .map_err(anyhow::Error::msg)?;
                if let Some(path) = stream.local_path() {
                    return Ok(RemoteAudio::File { path, cache: None });
                }
                let format = stream.format.to_ascii_lowercase();
                if selection.radio && matches!(format.as_str(), "mp3" | "aac" | "ogg") {
                    let response = stream.open_progressive().map_err(anyhow::Error::msg)?;
                    return ProgressiveSource::open(response, Some(&format))
                        .map(RemoteAudio::Stream);
                }
                let file = download(&stream, &dir)?;
                Ok(RemoteAudio::File {
                    path: file.path().to_owned(),
                    cache: Some(file),
                })
            })();
            Event::RemoteAudio(ticket, result)
        });
        self.send(ctx, move || {
            let lyrics = if details_provider.can("lyrics") {
                details_provider
                    .lyrics(&details_track.id)
                    .ok()
                    .map_or_else(Vec::new, |result| {
                        build_lyrics(&result.lrc, &result.translation)
                    })
            } else {
                Vec::new()
            };
            let cover = details_provider.cover(&details_track.image_url).ok();
            Event::RemoteDetails(ticket, lyrics, cover)
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Providers(providers, messages) => {
                    let selected = self
                        .source
                        .and_then(|i| self.providers.get(i))
                        .map(|p| &p.id);
                    self.source = selected
                        .and_then(|id| providers.iter().position(|p| &p.id == id))
                        .or_else(|| (!providers.is_empty()).then_some(0));
                    self.providers = providers;
                    self.waiting_providers = false;
                    if !messages.is_empty() {
                        self.show_error(messages.join("  "));
                    }
                }
                Event::Catalog(ticket, result) if ticket == self.search_ticket => {
                    self.waiting_search = false;
                    match result {
                        Ok(result) => {
                            self.remote_next_offset = self.remote_rows.len()
                                + self.remote_entries.len()
                                + result.tracks.len()
                                + result.entries.len();
                            self.remote_more = result.more
                                && (!result.tracks.is_empty() || !result.entries.is_empty());
                            self.remote_title = result.title;
                            self.remote_rows.extend(result.tracks);
                            self.remote_entries.extend(result.entries);
                        }
                        Err(error) => self.show_error(error),
                    }
                }
                Event::CatalogCover(ticket, cover) if ticket == self.search_ticket => {
                    self.catalog_cover =
                        cover.as_deref().and_then(|bytes| cover_texture(ctx, bytes));
                }
                Event::RemoteAudio(ticket, result) if ticket == self.load_ticket => {
                    self.waiting_track = false;
                    match result.and_then(|audio| match audio {
                        RemoteAudio::File { path, cache } => {
                            self.player.play_file(&path, Duration::ZERO).map(|()| cache)
                        }
                        RemoteAudio::Stream(source) => {
                            self.player.play_stream(source).map(|()| None)
                        }
                    }) {
                        Ok(cache) => self.remote_file = cache,
                        Err(error) => self.show_error(error.to_string()),
                    }
                }
                Event::RemoteDetails(ticket, lyrics, cover) if ticket == self.load_ticket => {
                    self.lyrics = lyrics;
                    self.cover = cover.as_deref().and_then(|bytes| cover_texture(ctx, bytes));
                }
                Event::Import(result) => {
                    self.importing = false;
                    match result {
                        Ok(paths) if !paths.is_empty() => self.add_paths(&paths),
                        Ok(_) if cfg!(target_os = "android") => {
                            self.message("系统媒体库中没有找到可导入的音乐")
                        }
                        Ok(_) => {}
                        Err(error) => self.show_error(error.to_string()),
                    }
                }
                Event::Setting(result) => match result {
                    Ok(()) => self.message("音源设置已保存"),
                    Err(error) => self.show_error(error),
                },
                Event::Update(event) => self.receive_update(ctx, *event),
                Event::License(event) => self.receive_license(ctx, *event),
                _ => {}
            }
        }
    }

    fn play_current(&mut self, ctx: &egui::Context, position: u64) {
        let Some(id) = self.library.session.queue.current().map(str::to_owned) else {
            return;
        };
        let Some(track) = self.library.track(&id).cloned() else {
            self.show_error("队列中的歌曲已移出资料库");
            return;
        };
        self.load_ticket += 1;
        self.seek_preview = None;
        self.waiting_track = false;
        match self
            .player
            .play_file(&track.path, Duration::from_millis(position))
        {
            Ok(()) => {
                self.active_remote = None;
                self.remote_file = None;
                self.active_local = Some(id.clone());
                self.library.played(&id);
                self.library.session.position_ms = position;
                self.lyrics = track.lyrics();
                self.cover = track.cover().and_then(|bytes| cover_texture(ctx, &bytes));
                self.persist();
            }
            Err(error) => {
                self.player.stop();
                self.active_local = None;
                self.active_remote = None;
                self.remote_file = None;
                self.cover = None;
                self.lyrics.clear();
                self.show_error(format!("无法播放 {}：{error}", track.title));
            }
        }
    }

    fn toggle_play(&mut self, ctx: &egui::Context) {
        if self.waiting_track {
            return;
        }
        if self.active_local.is_none() && self.active_remote.is_none() {
            if self.library.session.queue.current().is_none() && !self.library.tracks.is_empty() {
                self.library.session.queue.replace(
                    self.library.tracks.iter().map(|t| t.id.clone()).collect(),
                    0,
                );
            }
            self.play_current(ctx, self.library.session.position_ms);
        } else if self.player.has_ended() || !self.player.is_loaded() {
            if let Some(selection) = self.active_remote.clone() {
                self.play_from_source(ctx, selection);
            } else {
                self.play_current(ctx, 0);
            }
        } else if self.player.is_paused() {
            self.player.resume();
        } else {
            self.player.pause();
            self.persist();
        }
    }

    fn step(&mut self, ctx: &egui::Context, previous: bool, manual: bool) {
        if self.active_remote.is_some() {
            return;
        }
        let queue = &mut self.library.session.queue;
        let next = if previous {
            queue.previous()
        } else {
            queue.next(manual)
        };
        if next.is_some() {
            self.play_current(ctx, 0);
        } else if !manual {
            self.player.pause();
        }
    }

    fn current_track(&self) -> Option<&Track> {
        self.active_local
            .as_deref()
            .or_else(|| self.library.session.queue.current())
            .and_then(|id| self.library.track(id))
    }

    fn persist(&mut self) -> bool {
        if self.active_local.is_some() {
            self.library.session.position_ms =
                self.player.position().as_millis().min(u64::MAX as u128) as u64;
        }
        self.saved_at = Instant::now();
        if let Err(error) = self.library.save() {
            self.show_error(format!("保存资料库失败：{error}"));
            return false;
        }
        true
    }

    fn message(&mut self, text: impl Into<String>) {
        self.notice = text.into();
        self.error = false;
    }
    fn show_error(&mut self, text: impl Into<String>) {
        self.notice = text.into();
        self.error = true;
    }
}

impl eframe::App for MusicApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive(ctx);
        let dropped: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_paths(&dropped);
        }
        if self.active_local.is_some() && !self.player.is_paused() && self.player.has_ended() {
            self.step(ctx, false, false);
        }
        if self.active_remote.is_some()
            && self.player.has_ended()
            && let Some(error) = self.player.take_stream_error()
        {
            self.show_error(error);
        }
        if self.active_local.is_some() && self.saved_at.elapsed() >= Duration::from_secs(8) {
            self.persist();
        }
        if !self.player.is_paused()
            || self.waiting_track
            || self.waiting_search
            || self.waiting_providers
        {
            ctx.request_repaint_after(Duration::from_millis(140));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::BrowserBack)) {
            if self.page == Page::Online
                && let Some(previous) = self.remote_history.pop()
            {
                self.load_catalog(ctx, previous, 0);
            } else if self.page != Page::Library {
                self.page = Page::Library;
            }
        }
        #[cfg(not(target_os = "android"))]
        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                self.toggle_play(ctx);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                self.step(ctx, false, true);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                self.step(ctx, true, true);
            }
        }
        self.render(ctx);
        #[cfg(target_os = "windows")]
        if !self.rendered {
            self.rendered = true;
            crate::update::windows::mark_ready();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist();
    }
}

fn cover_texture(ctx: &egui::Context, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(480, 480).to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ctx.load_texture(
        "current-cover",
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}

fn download(stream: &Stream, dir: &Path) -> Result<tempfile::NamedTempFile> {
    const LIMIT: u64 = 128 * 1024 * 1024;
    let format = stream.format.trim_start_matches('.').to_ascii_lowercase();
    if format.contains("m3u")
        || stream
            .url
            .split('?')
            .next()
            .is_some_and(|url| url.to_ascii_lowercase().ends_with(".m3u8"))
    {
        bail!("此音源返回 HLS 播放列表，当前版本支持可下载的音频文件");
    }
    let response = stream.open().map_err(anyhow::Error::msg)?;
    if response.content_length().is_some_and(|size| size > LIMIT) {
        bail!("音频超过 128 MiB，无法缓存播放");
    }
    let suffix = if format.bytes().all(|b| b.is_ascii_alphanumeric()) && format.len() <= 8 {
        format!(".{format}")
    } else {
        ".audio".into()
    };
    std::fs::create_dir_all(dir)?;
    let file = tempfile::Builder::new()
        .prefix("audio-")
        .suffix(&suffix)
        .tempfile_in(dir)?;
    let mut writer = File::options()
        .write(true)
        .open(file.path())
        .context("无法打开音频缓存")?;
    if std::io::copy(&mut response.take(LIMIT + 1), &mut writer)? > LIMIT {
        bail!("音频超过 128 MiB，无法缓存播放");
    }
    writer.flush()?;
    Ok(file)
}
