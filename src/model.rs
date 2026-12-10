use std::collections::HashSet;
use std::fs::{self, File, Metadata};
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey};
use regex::Regex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

const LIBRARY_FILE: &str = "library-rust.json";
const SUPPORTED_EXTENSIONS: &[&str] = &["mp3", "flac", "ogg", "wav", "m4a", "aac"];
const MAX_COVER_BYTES: u64 = 16 * 1024 * 1024;

static ARTIST_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i) / |;|、| feat\. | ft\. ").unwrap());
static DECIMAL_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{Nd}.]+$").unwrap());
static LRC_TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([0-9]+):([0-9]+)(?:[.:]([0-9]+))?\]").unwrap());

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub disc: u32,
    pub number: u32,
    pub duration_ms: u64,
}

impl Track {
    fn from_file(path: PathBuf) -> Self {
        let mut track = Self {
            id: make_id("track", &path.to_string_lossy()),
            path,
            ..Self::default()
        };
        if let Some(file) = read_tags(&track.path, true, false) {
            track.duration_ms = file
                .properties()
                .duration()
                .as_millis()
                .min(u64::MAX as u128) as u64;
            if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
                let clean = |value: Option<std::borrow::Cow<'_, str>>| {
                    value.map_or_else(String::new, |s| s.trim_matches('\0').trim().to_owned())
                };
                track.title = clean(tag.title());
                track.artist = clean(tag.artist());
                track.album = clean(tag.album());
                track.album_artist = tag
                    .get_string(&ItemKey::AlbumArtist)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                track.disc = tag.disk().unwrap_or_default();
                track.number = tag.track().unwrap_or_default();
            }
        }
        if track.title.is_empty() {
            let (title, artist) = name_of_file(&track.path);
            track.title = title;
            if track.artist.is_empty() {
                track.artist = artist;
            }
        }
        track
    }

    pub fn artist_names(&self) -> Vec<&str> {
        let mut seen = HashSet::new();
        ARTIST_SEPARATOR
            .split(&self.artist)
            .map(str::trim)
            .filter(|name| !name.is_empty() && seen.insert(go_lowercase(name)))
            .collect()
    }

    pub fn lyrics(&self) -> Vec<LyricLine> {
        for suffix in ["lrc", "LRC"] {
            if let Ok(bytes) = fs::read(self.path.with_extension(suffix)) {
                return parse_lrc(&String::from_utf8_lossy(&bytes));
            }
        }
        let Some(tagged) = read_tags(&self.path, false, false) else {
            return Vec::new();
        };
        tagged
            .tags()
            .iter()
            .find_map(|tag| {
                tag.get_string(&ItemKey::Lyrics)
                    .filter(|text| LRC_TIME.is_match(text))
            })
            .map_or_else(Vec::new, parse_lrc)
    }

    pub fn cover(&self) -> Option<Vec<u8>> {
        if let Some(file) = read_tags(&self.path, false, true) {
            let pictures = file.tags().iter().flat_map(|tag| tag.pictures());
            let preferred = pictures
                .clone()
                .find(|p| p.pic_type() == PictureType::CoverFront);
            if let Some(picture) = preferred.or_else(|| pictures.into_iter().next())
                && picture.data().len() as u64 <= MAX_COVER_BYTES
            {
                return Some(picture.data().to_vec());
            }
        }
        let root = self.path.parent()?;
        let mut candidates: Vec<_> = fs::read_dir(root)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_ascii_lowercase();
                let (stem, extension) = name.rsplit_once('.')?;
                let stem_rank = ["cover", "folder", "front", "album"]
                    .iter()
                    .position(|n| *n == stem)?;
                let ext_rank = ["jpg", "jpeg", "png"]
                    .iter()
                    .position(|n| *n == extension)?;
                Some((stem_rank * 3 + ext_rank, entry.path()))
            })
            .collect();
        candidates.sort();
        candidates.into_iter().find_map(|(_, path)| {
            let info = fs::metadata(&path).ok()?;
            (info.is_file() && info.len() <= MAX_COVER_BYTES)
                .then(|| fs::read(path).ok())
                .flatten()
        })
    }
}

fn read_tags(path: &Path, properties: bool, cover: bool) -> Option<TaggedFile> {
    let options = ParseOptions::new()
        .read_properties(properties)
        .read_cover_art(cover);
    Probe::open(path)
        .ok()?
        .guess_file_type()
        .ok()?
        .options(options)
        .read()
        .ok()
}

fn name_of_file(path: &Path) -> (String, String) {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    if let Some((before, after)) = name.split_once(" - ") {
        let (before, after) = (before.trim(), after.trim());
        if !before.is_empty() && !after.is_empty() && !DECIMAL_PREFIX.is_match(before) {
            return (after.to_owned(), before.to_owned());
        }
    }
    (name.into_owned(), String::new())
}

fn make_id(kind: &str, key: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(kind);
    hash.update([0]);
    hash.update(key);
    hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn go_lowercase(value: &str) -> String {
    value
        .chars()
        .map(|ch| ch.to_lowercase().next().unwrap_or(ch))
        .collect()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub tracks: Vec<String>,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    pub added: usize,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    #[serde(skip)]
    root: PathBuf,
    pub folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
    pub tracks: Vec<Track>,
    #[serde(alias = "likes")]
    pub liked: Vec<String>,
    pub playlists: Vec<Playlist>,
    pub recent: Vec<String>,
    pub session: Session,
}

impl Library {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        let mut library: Self = match read_json(&root.join(LIBRARY_FILE))? {
            Some(saved) => saved,
            None => load_go_library(&root)?,
        };
        library.root = root;
        library.session.queue.validate();
        library.session.volume = library.session.volume.clamp(0.0, 1.0);
        Ok(library)
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer(temp.as_file_mut(), self)?;
        temp.flush()?;
        temp.as_file().sync_all()?;
        temp.persist(self.root.join(LIBRARY_FILE))
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|track| track.id == id)
    }

    pub fn search(&self, query: &str) -> Vec<&Track> {
        let query = go_lowercase(query);
        let words: Vec<_> = query.split_whitespace().collect();
        self.tracks
            .iter()
            .filter(|track| {
                if words.is_empty() {
                    return true;
                }
                let text = go_lowercase(&format!(
                    "{}\n{}\n{}",
                    track.title,
                    track.artist_names().join("\n"),
                    track.album
                ));
                words.iter().all(|word| text.contains(word))
            })
            .collect()
    }

    pub fn add_paths(&mut self, paths: &[PathBuf]) -> ImportReport {
        let mut report = ImportReport::default();
        let mut seen: HashSet<_> = self.tracks.iter().map(|track| track.path.clone()).collect();
        for path in paths {
            let absolute = match std::path::absolute(path) {
                Ok(absolute) => absolute,
                Err(error) => {
                    report.error(path, &error);
                    continue;
                }
            };
            match fs::metadata(&absolute) {
                Ok(info) if info.is_dir() => {
                    if !self.folders.contains(&absolute) {
                        self.folders.push(absolute.clone());
                    }
                    self.scan_folder(&absolute, &mut seen, &mut report);
                }
                Ok(info) if valid_track_file(&absolute, &info) => {
                    if !self.files.contains(&absolute) {
                        self.files.push(absolute.clone());
                    }
                    self.add_file(absolute, &mut seen, &mut report);
                }
                Ok(_) => report.errors.push(format!(
                    "{}: unsupported or empty audio file",
                    path.display()
                )),
                Err(error) => report.error(path, &error),
            }
        }
        self.sort_tracks();
        report
    }

    pub fn rescan(&mut self) -> ImportReport {
        let mut paths = self.folders.clone();
        paths.extend(self.files.iter().cloned());
        self.tracks.clear();
        self.add_paths(&paths)
    }

    pub fn remove_folder(&mut self, path: &Path) -> bool {
        let Some(index) = self.folders.iter().position(|folder| folder == path) else {
            return false;
        };
        self.folders.remove(index);
        self.tracks.retain(|track| {
            !track.path.starts_with(path)
                || self
                    .folders
                    .iter()
                    .any(|folder| track.path.starts_with(folder))
                || self.files.contains(&track.path)
        });
        true
    }

    pub fn set_liked(&mut self, id: &str, on: bool) {
        match (on, self.liked.iter().position(|track| track == id)) {
            (true, None) => self.liked.insert(0, id.to_owned()),
            (false, Some(index)) => {
                self.liked.remove(index);
            }
            _ => {}
        }
    }

    pub fn played(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        self.recent.retain(|track| track != id);
        self.recent.insert(0, id.to_owned());
        self.recent.truncate(200);
    }

    pub fn create_playlist(&mut self, name: &str) -> String {
        let id = loop {
            let candidate = format!("{:016x}", fastrand::u64(..));
            if self
                .playlists
                .iter()
                .all(|playlist| playlist.id != candidate)
            {
                break candidate;
            }
        };
        self.playlists.push(Playlist {
            id: id.clone(),
            name: name.to_owned(),
            tracks: Vec::new(),
        });
        id
    }

    pub fn rename_playlist(&mut self, id: &str, name: &str) -> bool {
        let Some(playlist) = self.playlist_mut(id) else {
            return false;
        };
        playlist.name = name.to_owned();
        true
    }

    pub fn add_to_playlist(&mut self, id: &str, track: &str) -> bool {
        let Some(playlist) = self.playlist_mut(id) else {
            return false;
        };
        if playlist.tracks.iter().any(|item| item == track) {
            return false;
        }
        playlist.tracks.push(track.to_owned());
        true
    }

    pub fn remove_from_playlist(&mut self, id: &str, track: &str) -> bool {
        let Some(playlist) = self.playlist_mut(id) else {
            return false;
        };
        let len = playlist.tracks.len();
        playlist.tracks.retain(|item| item != track);
        len != playlist.tracks.len()
    }

    pub fn move_playlist_track(&mut self, id: &str, from: usize, to: usize) -> bool {
        let available: HashSet<_> = self.tracks.iter().map(|track| track.id.clone()).collect();
        let Some(playlist) = self.playlist_mut(id) else {
            return false;
        };
        let listed: Vec<_> = playlist
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(index, track)| available.contains(track).then_some(index))
            .collect();
        let (Some(&from), Some(&to)) = (listed.get(from), listed.get(to)) else {
            return false;
        };
        let track = playlist.tracks.remove(from);
        playlist.tracks.insert(to, track);
        true
    }

    pub fn delete_playlist(&mut self, id: &str) -> bool {
        let len = self.playlists.len();
        self.playlists.retain(|playlist| playlist.id != id);
        len != self.playlists.len()
    }

    fn playlist_mut(&mut self, id: &str) -> Option<&mut Playlist> {
        self.playlists.iter_mut().find(|playlist| playlist.id == id)
    }

    fn sort_tracks(&mut self) {
        self.tracks
            .sort_by_cached_key(|track| (go_lowercase(&track.title), track.path.clone()));
    }

    fn scan_folder(&mut self, root: &Path, seen: &mut HashSet<PathBuf>, report: &mut ImportReport) {
        let mut pending = vec![root.to_path_buf()];
        while let Some(folder) = pending.pop() {
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(error) => {
                    report.error(&folder, &error);
                    continue;
                }
            };
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        report.error(&folder, &error);
                        continue;
                    }
                };
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let path = entry.path();
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    pending.push(path);
                } else if supported_extension(&path)
                    && fs::metadata(&path).is_ok_and(|info| valid_track_file(&path, &info))
                {
                    self.add_file(path, seen, report);
                }
            }
        }
    }

    fn add_file(&mut self, path: PathBuf, seen: &mut HashSet<PathBuf>, report: &mut ImportReport) {
        if seen.insert(path.clone()) {
            self.tracks.push(Track::from_file(path));
            report.added += 1;
        }
    }
}

impl ImportReport {
    fn error(&mut self, path: &Path, error: &io::Error) {
        self.errors.push(format!("{}: {error}", path.display()));
    }
}

fn valid_track_file(path: &Path, info: &Metadata) -> bool {
    info.is_file() && info.len() > 0 && supported_extension(path)
}

fn supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            SUPPORTED_EXTENSIONS
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match File::open(path) {
        Ok(file) => Ok(Some(serde_json::from_reader(BufReader::new(file))?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn load_go_library(root: &Path) -> io::Result<Library> {
    #[derive(Deserialize)]
    #[serde(default)]
    struct Index {
        version: u32,
        tracks: Vec<Entry>,
    }

    impl Default for Index {
        fn default() -> Self {
            Self {
                version: 2,
                tracks: Vec::new(),
            }
        }
    }

    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Entry {
        path: PathBuf,
        title: String,
        artist: String,
        album: String,
        album_artist: String,
        duration: u64,
        track: u32,
        disc: u32,
    }

    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct GoSession {
        queue: Vec<GoTrack>,
        order: Vec<usize>,
        at: Option<usize>,
        shuffle: bool,
        repeat: u32,
        position: u64,
    }

    #[derive(Deserialize)]
    struct GoTrack {
        id: String,
    }

    let legacy_dir = if root.join("library.json").is_file() {
        root.to_path_buf()
    } else {
        root.join("local")
    };
    let Some(mut library) = read_json::<Library>(&legacy_dir.join("library.json"))? else {
        return Ok(Library::default());
    };
    if let Some(index) = read_json::<Index>(&legacy_dir.join("index.json"))
        .ok()
        .flatten()
        && index.version == 2
    {
        library.tracks = index
            .tracks
            .into_iter()
            .filter(|entry| {
                library
                    .folders
                    .iter()
                    .any(|folder| entry.path.starts_with(folder))
            })
            .map(|entry| Track {
                id: make_id("track", &entry.path.to_string_lossy()),
                path: entry.path,
                title: entry.title,
                artist: entry.artist,
                album: entry.album,
                album_artist: entry.album_artist,
                duration_ms: entry.duration,
                number: entry.track,
                disc: entry.disc,
            })
            .collect();
        library.sort_tracks();
    } else if !library.folders.is_empty() {
        library.rescan();
    }
    if let Some(saved) = read_json::<GoSession>(&root.join("session.json"))
        .ok()
        .flatten()
    {
        library.session = Session {
            queue: Queue {
                items: saved.queue.into_iter().map(|track| track.id).collect(),
                order: saved.order,
                at: saved.at,
                shuffle: saved.shuffle,
                repeat: match saved.repeat % 3 {
                    1 => Repeat::All,
                    2 => Repeat::One,
                    _ => Repeat::Off,
                },
            },
            position_ms: saved.position,
            ..Session::default()
        };
    }
    Ok(library)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub queue: Queue,
    pub position_ms: u64,
    pub volume: f32,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            queue: Queue::default(),
            position_ms: 0,
            volume: 1.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Queue<T = String> {
    items: Vec<T>,
    order: Vec<usize>,
    at: Option<usize>,
    shuffle: bool,
    pub repeat: Repeat,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            order: Vec::new(),
            at: None,
            shuffle: false,
            repeat: Repeat::Off,
        }
    }
}

impl<T> Queue<T> {
    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn current(&self) -> Option<&T> {
        self.current_index().and_then(|index| self.items.get(index))
    }

    pub fn current_index(&self) -> Option<usize> {
        self.at.and_then(|at| self.order.get(at).copied())
    }

    pub fn play_order(&self) -> (&[usize], Option<usize>) {
        (&self.order, self.at)
    }

    pub fn select(&mut self, index: usize) -> Option<&T> {
        self.at = Some(self.order.iter().position(|&item| item == index)?);
        self.current()
    }

    pub fn replace(&mut self, items: Vec<T>, index: usize) {
        if items.is_empty() {
            return;
        }
        let index = index.min(items.len() - 1);
        self.items = items;
        self.order = (0..self.items.len()).collect();
        self.at = Some(index);
        if self.shuffle {
            self.shuffle_from(index);
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.order.clear();
        self.at = None;
    }

    pub fn next(&mut self, manual: bool) -> Option<&T> {
        let at = self.at?;
        if !manual && self.repeat == Repeat::One {
            return self.current();
        }
        let next = at + 1;
        if next == self.order.len() && !manual && self.repeat == Repeat::Off {
            return None;
        }
        self.at = Some(next % self.order.len());
        self.current()
    }

    pub fn previous(&mut self) -> Option<&T> {
        let at = self.at?;
        self.at = Some(at.checked_sub(1).unwrap_or(self.order.len() - 1));
        self.current()
    }

    pub fn enqueue(&mut self, item: T) -> bool
    where
        T: PartialEq,
    {
        if self.items.contains(&item) {
            return false;
        }
        self.order.push(self.items.len());
        self.items.push(item);
        self.at.get_or_insert(0);
        true
    }

    pub fn play_next(&mut self, item: T, matches: impl Fn(&T) -> bool) -> bool {
        let Some(mut at) = self.at else {
            self.extend([item]);
            return true;
        };
        if matches(&self.items[self.order[at]]) {
            return false;
        }
        let index = if let Some(previous) = self.order.iter().position(|&i| matches(&self.items[i]))
        {
            let index = self.order.remove(previous);
            at -= usize::from(previous < at);
            index
        } else {
            let index = self.items.len();
            self.items.push(item);
            index
        };
        self.order.insert(at + 1, index);
        self.at = Some(at);
        true
    }

    pub fn extend(&mut self, items: impl IntoIterator<Item = T>) {
        let start = self.items.len();
        self.items.extend(items);
        if self.items.len() == start {
            return;
        }
        self.order.extend(start..self.items.len());
        let was_empty = self.at.is_none();
        let at = *self.at.get_or_insert(0);
        if self.shuffle {
            fastrand::shuffle(&mut self.order[at + usize::from(!was_empty)..]);
        }
    }

    pub fn remove(&mut self, index: usize) -> bool {
        let Some(at) = self.order.iter().position(|&candidate| candidate == index) else {
            return false;
        };
        self.order.remove(at);
        self.items.remove(index);
        for candidate in &mut self.order {
            if *candidate > index {
                *candidate -= 1;
            }
        }
        self.at = self.at.and_then(|current| {
            if self.order.is_empty() {
                return None;
            }
            Some((current - usize::from(at < current)).min(self.order.len() - 1))
        });
        true
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        let Some(index) = self.current_index() else {
            return;
        };
        if self.shuffle {
            self.shuffle_from(index);
        } else {
            self.order.sort_unstable();
            self.at = Some(index);
        }
    }

    fn shuffle_from(&mut self, index: usize) {
        fastrand::shuffle(&mut self.order);
        if let Some(at) = self.order.iter().position(|&candidate| candidate == index) {
            self.order.swap(0, at);
            self.at = Some(0);
        }
    }

    fn validate(&mut self) {
        let len = self.items.len();
        if len == 0 {
            self.clear();
        } else if self.order.len() != len
            || self.at.is_none_or(|at| at >= len)
            || self.order.iter().any(|&index| index >= len)
            || self.order.iter().collect::<HashSet<_>>().len() != len
        {
            self.order = (0..len).collect();
            self.at = Some(0);
            if self.shuffle {
                self.shuffle_from(0);
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LyricLine {
    pub at_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub translation: String,
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    build_lyrics(lrc, "")
}

pub fn build_lyrics(lrc: &str, translation: &str) -> Vec<LyricLine> {
    // Keep sub-millisecond precision while matching translations and sorting duplicate time tags.
    const MS: u64 = 1_000_000;
    let mut timed = lrc_lines(lrc);
    for (at, text, _) in lrc_lines(translation) {
        let nearest = timed
            .iter_mut()
            .enumerate()
            .filter_map(|(index, line)| {
                let gap = line.0.abs_diff(at);
                (gap < 1_500 * MS).then_some((gap, index, line))
            })
            .min_by_key(|(gap, index, _)| (*gap, *index));
        if let Some((_, _, line)) = nearest
            && line.2.is_empty()
        {
            line.2 = text;
        }
    }
    let mut lines = Vec::with_capacity(timed.len());
    for index in 0..timed.len() {
        let end = timed[index].0.saturating_add(6_000 * MS);
        let end = timed
            .get(index + 1)
            .map_or(end, |(next, _, _)| end.min(*next));
        let (at, text, translation) = &mut timed[index];
        lines.push(LyricLine {
            at_ms: *at / MS,
            end_ms: end / MS,
            text: std::mem::take(text),
            translation: std::mem::take(translation),
        });
    }
    lines
}

fn lrc_lines(lrc: &str) -> Vec<(u64, String, String)> {
    let mut timed = Vec::new();
    for raw in lrc.split('\n') {
        let matches: Vec<_> = LRC_TIME.captures_iter(raw).collect();
        let Some(last) = matches.last().and_then(|digits| digits.get(0)) else {
            continue;
        };
        let text = raw[last.end()..].trim();
        if text.is_empty() {
            continue;
        }
        for digits in matches {
            let (Ok(min), Ok(sec)) = (digits[1].parse::<u64>(), digits[2].parse::<u64>()) else {
                continue;
            };
            let fraction = digits.get(3).map_or(0, |fraction| {
                let fraction = fraction.as_str();
                let precision = fraction.len().min(9);
                fraction[..precision].parse::<u64>().unwrap_or(0) * 10_u64.pow(9 - precision as u32)
            });
            if let Some(at) = min
                .checked_mul(60)
                .and_then(|total| total.checked_add(sec))
                .and_then(|total| total.checked_mul(1_000_000_000))
                .and_then(|total| total.checked_add(fraction))
            {
                timed.push((at, text.to_owned(), String::new()));
            }
        }
    }
    timed.sort_by_key(|line| line.0);
    timed
}

#[cfg(test)]
#[path = "model/tests.rs"]
mod tests;
