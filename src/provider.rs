mod account;
mod catalog;
mod host;
mod jamendo;
mod public_catalogs;
mod roamdial;
mod search_params;
mod starters;

#[cfg(test)]
mod tests;

pub(crate) use account::{Account, LoginInteraction, LoginPrompt};
pub use catalog::{Catalog, CatalogEntry, CatalogKind};
pub use starters::CommunityPackage;

pub(crate) fn is_starter(id: &str) -> bool {
    starters::is_starter(id)
}

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use reqwest::Url;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

type Settings = BTreeMap<String, String>;
type Storage = BTreeMap<String, Value>;

#[derive(Clone)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub version: String,
    pub settings: Vec<Setting>,
    dir: PathBuf,
    entry: PathBuf,
    data_dir: PathBuf,
    permissions: Vec<String>,
    request_headers: Vec<RequestHeaders>,
    translations: BTreeMap<String, String>,
    platform: crate::platform::Platform,
    exports: BTreeSet<String>,
    session: Arc<Mutex<Option<host::Session>>>,
    public_catalog: Option<public_catalogs::PublicCatalog>,
    jamendo_installation: Option<crate::authorization::Installation>,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("id", &self.id)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub key: String,
    pub label: String,
    pub help: String,
    pub link: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub options: Vec<SettingOption>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SettingOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    id: String,
    name: String,
    version: String,
    main: String,
    #[serde(default)]
    settings: Vec<Setting>,
    #[serde(default)]
    permissions: Permissions,
    #[serde(default, rename = "requestHeaders")]
    request_headers: Vec<RequestHeaders>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Permissions {
    network: Vec<String>,
    #[serde(rename = "requestHeaders")]
    request_headers: Vec<RequestHeaders>,
}

#[derive(Clone, Debug, Deserialize)]
struct RequestHeaders {
    hosts: Vec<String>,
    #[serde(default)]
    kinds: Vec<String>,
    headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub image_url: String,
    pub unavailable: bool,
}

impl<'de> Deserialize<'de> for RemoteTrack {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Track {
            id: String,
            name: String,
            artists: Option<Vec<Artist>>,
            album: Option<Album>,
            duration: f64,
            image_url: String,
            unavailable: bool,
        }
        #[derive(Deserialize)]
        struct Artist {
            name: String,
        }
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Album {
            name: String,
            image_url: String,
        }

        let Track {
            id,
            name,
            artists,
            album,
            duration,
            image_url,
            unavailable,
        } = Track::deserialize(deserializer)?;
        let album = album.unwrap_or_default();
        Ok(Self {
            id,
            title: name,
            artist: artists
                .unwrap_or_default()
                .into_iter()
                .map(|artist| artist.name)
                .collect::<Vec<_>>()
                .join(", "),
            album: album.name,
            duration_ms: duration.max(0.0) as u64,
            image_url: if image_url.is_empty() {
                album.image_url
            } else {
                image_url
            },
            unavailable,
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SearchResult {
    #[serde(deserialize_with = "default_if_null")]
    pub tracks: Vec<RemoteTrack>,
    pub more: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Stream {
    pub url: String,
    #[serde(rename = "type")]
    pub format: String,
    #[serde(deserialize_with = "default_if_null")]
    pub headers: BTreeMap<String, String>,
    #[serde(skip)]
    plugin_dir: PathBuf,
}

impl Stream {
    pub fn open(&self) -> Result<reqwest::blocking::Response, String> {
        let url = host::http_url(&self.url)?;
        host::open_media(url, &self.headers, Some(std::time::Duration::from_secs(45)))
    }

    pub fn open_progressive(&self) -> Result<reqwest::blocking::Response, String> {
        let url = host::http_url(&self.url)?;
        host::open_media(url, &self.headers, None)
    }

    /// Plugin files can be served only from the plugin's own directory.
    pub fn local_path(&self) -> Option<PathBuf> {
        plugin_file(&self.plugin_dir, &self.url)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Lyrics {
    pub lrc: String,
    pub translation: String,
    pub lines: Value,
}

impl Provider {
    pub fn discover(root: &Path) -> Result<Vec<Self>, String> {
        fs::create_dir_all(root).map_err(display)?;
        let mut candidates = BTreeMap::<String, PathBuf>::new();
        for entry in fs::read_dir(root).map_err(display)?.filter_map(Result::ok) {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let dir = entry.path();
            let Ok(manifest) = read_json::<Manifest>(&dir.join("plugin.json")) else {
                continue;
            };
            let id = manifest.id;
            match candidates.entry(id.clone()) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(dir);
                }
                std::collections::btree_map::Entry::Occupied(mut slot) => {
                    let canonical = dir.file_name().is_some_and(|name| name == id.as_str());
                    let existing_canonical = slot
                        .get()
                        .file_name()
                        .is_some_and(|name| name == id.as_str());
                    if canonical || !existing_canonical && dir < *slot.get() {
                        slot.insert(dir);
                    }
                }
            }
        }
        let mut providers = candidates
            .into_values()
            .filter_map(|dir| Self::load(root, &dir).ok())
            .collect::<Vec<_>>();
        providers.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Ok(providers)
    }

    pub fn install_starters(root: &Path) -> Vec<String> {
        starters::install(root)
    }

    pub(crate) fn builtin_public(root: &Path) -> Vec<Self> {
        public_catalogs::providers(root)
    }

    pub(crate) fn is_public_catalog(&self) -> bool {
        self.public_catalog.is_some()
    }

    pub(crate) fn is_jamendo(&self) -> bool {
        matches!(
            self.public_catalog,
            Some(public_catalogs::PublicCatalog::Jamendo)
        )
    }

    pub(crate) fn needs_configuration(&self) -> bool {
        self.is_jamendo() && self.jamendo_installation.is_none() && !self.encrypted_path().is_file()
    }

    pub(crate) fn set_jamendo_installation(
        &mut self,
        installation: Option<&crate::authorization::Installation>,
    ) {
        if self.is_jamendo() {
            self.jamendo_installation = installation.cloned();
        }
    }

    pub(crate) fn jamendo_page(&self, kind: CatalogKind, id: &str) -> Option<String> {
        self.is_jamendo()
            .then(|| jamendo::page_url(kind, id))
            .flatten()
    }

    pub fn install_community(root: &Path, package: &CommunityPackage) -> Result<(), String> {
        starters::install_community(root, package)
    }

    fn load(root: &Path, dir: &Path) -> Result<Self, String> {
        let dir = dir.canonicalize().map_err(display)?;
        let manifest: Manifest = read_json(&dir.join("plugin.json"))?;
        if !valid_id(&manifest.id) || manifest.name.is_empty() || manifest.main.is_empty() {
            return Err("Invalid plugin manifest".into());
        }
        let entry = dir.join(&manifest.main).canonicalize().map_err(display)?;
        if !entry.starts_with(&dir) || !entry.is_file() {
            return Err("Plugin entry escapes its directory".into());
        }
        let translations: BTreeMap<String, String> =
            read_optional(&dir.join("locales/zh-CN.json"))?;
        let translate = |text: &str| -> String {
            translations
                .get(text)
                .cloned()
                .unwrap_or_else(|| text.to_owned())
        };
        let name = translate(&manifest.name);
        let mut settings = manifest.settings;
        for setting in &mut settings {
            setting.label = translate(&setting.label);
            setting.help = translate(&setting.help);
            for option in &mut setting.options {
                option.label = translate(&option.label);
            }
        }
        let mut provider = Self {
            id: manifest.id.clone(),
            name,
            version: manifest.version,
            settings,
            dir,
            entry,
            data_dir: root.join(".data").join(&manifest.id),
            permissions: manifest.permissions.network,
            request_headers: manifest
                .request_headers
                .into_iter()
                .chain(manifest.permissions.request_headers)
                .collect(),
            translations,
            platform: crate::platform::Platform::default(),
            exports: BTreeSet::new(),
            session: Arc::default(),
            public_catalog: None,
            jamendo_installation: None,
        };
        provider.exports = host::exports(&provider)?;
        Ok(provider)
    }

    pub fn can(&self, method: &str) -> bool {
        self.exports.contains(method)
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        if self.is_jamendo() && key == jamendo::CLIENT_ID {
            return self
                .read_storage(true)
                .ok()?
                .remove(key)?
                .as_str()
                .map(str::to_owned);
        }
        read_optional::<Settings>(&self.data_dir.join("settings.json"))
            .unwrap_or_default()
            .remove(key)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let mut session = self.session.lock().map_err(display)?;
        if self.is_jamendo() && key == jamendo::CLIENT_ID {
            return jamendo::set_client_id(self, value);
        }
        let path = self.data_dir.join("settings.json");
        let mut settings: Settings = read_optional(&path)?;
        settings.insert(key.to_owned(), value.to_owned());
        write_json(&path, &settings)?;
        if session.is_some() && self.can("setSetting") {
            self.dispatch(
                &mut session,
                "setSetting",
                json!({"key":key, "value":value}),
            )?;
        }
        Ok(())
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        if !self.can(method) {
            return Err(format!("{method}: unsupported by {}", self.name));
        }
        let mut session = self.session.lock().map_err(display)?;
        self.dispatch(&mut session, method, params)
    }

    fn dispatch(
        &self,
        session: &mut Option<host::Session>,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        if session.is_none() {
            *session = Some(host::Session::start(self.clone())?);
        }
        let result = session
            .as_ref()
            .ok_or("Plugin runtime is unavailable")?
            .call(method, params, None);
        match result {
            Ok(result) => result,
            Err(error) => {
                *session = None;
                Err(error)
            }
        }
    }

    pub fn search(&self, query: &str, offset: usize) -> Result<SearchResult, String> {
        if let Some(catalog) = self.public_catalog {
            return catalog.search(self, query, offset);
        }
        if self.native_roamdial() {
            return roamdial::search(query, offset);
        }
        self.call_typed("search", self.search_params(query, "tracks", offset))
    }

    pub(crate) fn native_roamdial(&self) -> bool {
        self.id == "roamdial"
            && self.version == "0.1.0"
            && allows(&self.permissions, "roamdial.com")
    }

    fn search_params(&self, query: &str, kind: &str, offset: usize) -> Value {
        let mut params = json!({"query": query, "kind": kind, "offset": offset});
        if self.id == "fanqie-music" {
            params["keyword"] = Value::String(query.to_owned());
        }
        params
    }

    pub fn stream(&self, id: &str, quality: &str) -> Result<Stream, String> {
        let mut stream = if let Some(catalog) = self.public_catalog {
            catalog.stream(self, id)?
        } else if self.native_roamdial() {
            roamdial::stream(id)?
        } else {
            self.call_typed("stream", json!({"id": id, "quality": quality}))?
        };
        stream.plugin_dir = self.dir.clone();
        if stream.url.starts_with("file://") {
            if stream.local_path().is_none() {
                return Err("File stream is outside the plugin folder or does not exist".into());
            }
        } else {
            let url = host::http_url(&stream.url)?;
            for (key, value) in self.headers_for(&url, "audio") {
                if !stream
                    .headers
                    .keys()
                    .any(|existing| existing.eq_ignore_ascii_case(&key))
                {
                    stream.headers.insert(key, value);
                }
            }
        }
        Ok(stream)
    }

    pub fn lyrics(&self, id: &str) -> Result<Lyrics, String> {
        self.call_typed("lyrics", json!({"id": id}))
    }

    pub fn cover(&self, url: &str) -> Result<Vec<u8>, String> {
        const LIMIT: u64 = 8 * 1024 * 1024;
        let url = url
            .replace("{size}", "480")
            .replace("%7Bsize%7D", "480")
            .replace("%7bsize%7d", "480");
        let mut bytes = Vec::new();
        if url.starts_with("file://") {
            let file = plugin_file(&self.dir, &url)
                .ok_or("File cover is outside the plugin folder or does not exist")?;
            fs::File::open(file)
                .map_err(display)?
                .take(LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(display)?;
        } else {
            let url = host::http_url(&url)?;
            let headers = self.headers_for(&url, "image");
            host::open_media(url, &headers, Some(std::time::Duration::from_secs(45)))?
                .take(LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(display)?;
        }
        if bytes.len() as u64 > LIMIT {
            return Err("Plugin cover exceeds 8 MiB".into());
        }
        Ok(bytes)
    }

    fn call_typed<T: DeserializeOwned + Default>(
        &self,
        method: &str,
        params: Value,
    ) -> Result<T, String> {
        let value = self.call(method, params)?;
        if value.is_null() {
            return Ok(T::default());
        }
        serde_json::from_value(value).map_err(|error| format!("{} {method}: {error}", self.name))
    }

    pub fn headers_for(&self, url: &Url, kind: &str) -> BTreeMap<String, String> {
        let Some(hostname) = url.host_str() else {
            return BTreeMap::new();
        };
        if !allows(&self.permissions, hostname) {
            return BTreeMap::new();
        }
        let settings =
            read_optional::<Settings>(&self.data_dir.join("settings.json")).unwrap_or_default();
        let storage = self.read_storage(true).unwrap_or_default();
        let mut headers = BTreeMap::new();
        for rule in &self.request_headers {
            if !rule.kinds.is_empty() && !rule.kinds.iter().any(|value| value == kind) {
                continue;
            }
            let reaches = rule.hosts.iter().any(|pattern| {
                if let Some(key) = pattern
                    .strip_prefix("{setting:")
                    .and_then(|value| value.strip_suffix('}'))
                {
                    return settings
                        .get(key)
                        .and_then(|value| {
                            let value = value.trim();
                            if value.contains("://") {
                                Url::parse(value).ok()
                            } else {
                                Url::parse(&format!("http://{value}")).ok()
                            }
                        })
                        .is_some_and(|url| url.host_str() == Some(hostname));
                }
                pattern != "*" && host_matches(pattern, hostname)
            });
            if !reaches {
                continue;
            }
            for (key, value) in &rule.headers {
                let key = key.to_ascii_lowercase();
                if matches!(key.as_str(), "host" | "content-length") || headers.contains_key(&key) {
                    continue;
                }
                if let Some(value) = fill_header(value, &settings, &storage) {
                    headers.insert(key, value);
                }
            }
        }
        headers
    }
}

fn plugin_file(root: &Path, url: &str) -> Option<PathBuf> {
    let tail = url.strip_prefix("file://")?;
    let normalized;
    let url = if tail.starts_with('/') {
        url
    } else if cfg!(windows) && tail.as_bytes().get(1) == Some(&b':') {
        normalized = format!("file:///{tail}");
        &normalized
    } else {
        return None;
    };
    let path = Url::parse(url)
        .ok()?
        .to_file_path()
        .ok()?
        .canonicalize()
        .ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

fn fill_header(value: &str, settings: &Settings, storage: &Storage) -> Option<String> {
    use std::sync::LazyLock;
    static TEMPLATE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\{(setting|storage):([^{}]+)\}").unwrap());
    let mut missing = false;
    let result = TEMPLATE.replace_all(value, |capture: &regex::Captures<'_>| {
        let key = &capture[2];
        let value = match &capture[1] {
            "setting" => settings.get(key).cloned(),
            _ => storage
                .get(key)
                .filter(|value| !value.is_null())
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string())
                }),
        }
        .filter(|value| !value.is_empty());
        missing |= value.is_none();
        value.unwrap_or_default()
    });
    (!missing && !result.contains(['\r', '\n'])).then(|| result.into_owned())
}

fn default_if_null<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    d: D,
) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

fn allows(patterns: &[String], host: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| pattern == "*" || host_matches(pattern, host))
}

fn host_matches(pattern: &str, host: &str) -> bool {
    let pattern = pattern.to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    pattern == host
        || pattern.strip_prefix("*.").is_some_and(|suffix| {
            host.strip_suffix(suffix)
                .is_some_and(|prefix| prefix.len() > 1 && prefix.ends_with('.'))
        })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let file = fs::File::open(path).map_err(display)?;
    serde_json::from_reader(file).map_err(display)
}

fn read_optional<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    match fs::File::open(path) {
        Ok(file) => serde_json::from_reader(file).map_err(display),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(display(error)),
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing plugin state directory")?;
    fs::create_dir_all(parent).map_err(display)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(display)?;
    serde_json::to_writer(&mut file, value).map_err(display)?;
    file.flush().map_err(display)?;
    file.persist(path).map_err(display)?;
    Ok(())
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}
