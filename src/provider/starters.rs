use std::{
    fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Mutex,
    thread,
    time::Duration,
};

use boa_engine::{
    Context, Module, Source, builtins::promise::PromiseState, module::IdleModuleLoader,
};
use reqwest::{
    StatusCode, Url,
    blocking::{Client, ClientBuilder},
    redirect::Policy,
};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{Manifest, Provider, display, read_json, valid_id};

#[derive(Clone, Debug, Deserialize)]
pub struct CommunityPackage {
    pub id: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub platforms: Vec<String>,
}

impl CommunityPackage {
    pub fn supports_current_platform(&self) -> bool {
        let platform = std::env::consts::OS;
        matches!(platform, "windows" | "android")
            && self.platforms.iter().any(|item| item == platform)
    }
}

struct Starter {
    id: &'static str,
    version: &'static str,
    sha256: &'static str,
    url: &'static str,
}

// Same nine archives and digests as internal/plugin/starter.go at the migration base.
const STARTERS: [Starter; 9] = [
    Starter {
        id: "netease",
        version: "1.0.0",
        sha256: "082860f1c943fffbd420cb1b60c1a3fae39966f1af906f98caae4712a5153ee0",
        url: "https://github.com/hubandad/mygo-music-netease/releases/download/v1.0.0/mygo-music-netease-1.0.0.zip",
    },
    Starter {
        id: "bilibili",
        version: "0.4.2",
        sha256: "e064e5046b2ce85ac31da8a1c49dcd17100d65e6a0bf384fd07c7388a5330e95",
        url: "https://codeload.github.com/GentleM4dman/mygo-music-bilibili/zip/43d15cca5f2eb3616bb7718a752b8e240b6c5cc5",
    },
    Starter {
        id: "kugou-lite",
        version: "1.5.1",
        sha256: "6aba7d51c1f0a9495556b4f9096b5ff8e28b1ac6ec1d40807b8b6c3eb82445db",
        url: "https://codeload.github.com/bitbyte404/mygo-music-kugou-lite/zip/e9c234f5abb6caa2fc73829bca225f863108ade8",
    },
    Starter {
        id: "migu",
        version: "0.2.4",
        sha256: "b69b8eb9e50fb887e5d3a4234873a653ce5a5b8af9e684105de22a9089d72866",
        url: "https://github.com/Maker-World/MygoMusicMigu/releases/download/v0.2.4/mygo-music-migu-0.2.4.zip",
    },
    Starter {
        id: "qqmusic",
        version: "0.3.5",
        sha256: "582a22a363c22c8895e5157e10888495f090445ab22dc6237fc745ad111e2d01",
        url: "https://github.com/Lorpaves/mygo-music-qqmusic/releases/download/v0.3.5/plugin.zip",
    },
    Starter {
        id: "mygo-queyue",
        version: "0.1.0",
        sha256: "f4b9574b3cc763aa85372c9d87678d7ece2d5609e70aff82c98de162b26bc3d2",
        url: "https://codeload.github.com/popeyelau/mygo-queyue/zip/76ec66a1e35447f97c042d851b9fc07a5a5c93cd",
    },
    Starter {
        id: "bodian",
        version: "0.3.3",
        sha256: "13d0ad894674a90e5ad9de68cdddee073a0d4f1fe10dae1838a9eb4d5c6c53e0",
        url: "https://github.com/amqsy/mygo-music-bodian/releases/download/v0.3.3/bodian-v0.3.3.zip",
    },
    Starter {
        id: "incompetech",
        version: "0.2.2",
        sha256: "64b5a0de415d3f267ca0a89cb645f7ea6a50bd6d92e2cffbfed135118439aa9d",
        url: "https://github.com/Jimmyzzt/mygo-music-incompetech/releases/download/v0.2.2/mygo-music-incompetech.zip",
    },
    Starter {
        id: "roamdial",
        version: "0.1.0",
        sha256: "8d18451e308f233eaf2cadd95e22f114351c6c216e626373f342f68a92ddfe6b",
        url: "https://codeload.github.com/GYRYEZ/mygo-music-roamdial/zip/54a64dff2b58f590c898bd682360ca3c7205d0f0",
    },
];

const MAX_ZIP_BYTES: u64 = 32 * 1024 * 1024;
const MAX_EXPANDED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;
// The Android fork is based on MyGo Music 0.1.26. App versions here start again at 0.1.0.
const MYGO_PLUGIN_BASELINE: Version = Version::new(0, 1, 26);
static INSTALLING: Mutex<()> = Mutex::new(());

pub(super) fn is_starter(id: &str) -> bool {
    STARTERS.iter().any(|starter| starter.id == id)
}

pub(super) fn install(root: &Path) -> Vec<String> {
    let Ok(_guard) = INSTALLING.lock() else {
        return vec!["Starter installer is unavailable".into()];
    };
    let state = root.join(".android-starter-sources");
    if let Err(error) = fs::create_dir_all(&state) {
        return vec![display(error)];
    }
    let client = download_client().build();
    let client = match client {
        Ok(client) => client,
        Err(error) => return vec![display(error.without_url())],
    };

    thread::scope(|scope| {
        STARTERS
            .iter()
            .map(|starter| {
                let state = &state;
                let client = &client;
                (
                    starter.id,
                    scope.spawn(move || install_one(root, state, starter, client)),
                )
            })
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|(id, task)| match task.join() {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(format!("{id}: {error}")),
                Err(_) => Some(format!("{id}: starter installer worker stopped")),
            })
            .collect()
    })
}

fn install_one(
    root: &Path,
    state: &Path,
    starter: &Starter,
    client: &Client,
) -> Result<(), String> {
    let marker = state.join(starter.id);
    if marker.try_exists().map_err(display)? {
        return Ok(());
    }
    if installed(root, starter.id)? {
        return fs::write(marker, []).map_err(display);
    }
    let zip = download_archive(client, starter.url)?;
    verify_archive(&zip, starter.sha256)?;

    let temp = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(root)
        .map_err(display)?;
    let plugin_dir = unpack(&zip, temp.path())?;
    let manifest: Manifest = read_json(&plugin_dir.join("plugin.json"))?;
    if manifest.id != starter.id || manifest.version != starter.version {
        return Err("Starter archive identifier or version differs".into());
    }
    Provider::load(root, &plugin_dir)?;
    if !installed(root, starter.id)? {
        fs::rename(plugin_dir, root.join(starter.id)).map_err(display)?;
    }
    fs::write(marker, []).map_err(display)
}

fn installed(root: &Path, id: &str) -> Result<bool, String> {
    Ok(installed_directory(root, id)?.is_some())
}

fn installed_directory(root: &Path, id: &str) -> Result<Option<PathBuf>, String> {
    let exact = root.join(id);
    match fs::symlink_metadata(&exact) {
        Ok(_) => return Ok(Some(exact)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(display(error)),
    }
    for entry in fs::read_dir(root).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if read_json::<Manifest>(&entry.path().join("plugin.json"))
            .is_ok_and(|manifest| manifest.id == id)
        {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

fn download_client() -> ClientBuilder {
    Client::builder()
        .user_agent("mygo-music-rust")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .https_only(true)
}

fn download_archive(client: &Client, url: impl reqwest::IntoUrl) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|error| display(error.without_url()))?;
    if response.status() != StatusCode::OK {
        return Err(format!(
            "Plugin archive download failed (HTTP {})",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ZIP_BYTES)
    {
        return Err("Plugin archive exceeds 32 MiB".into());
    }
    let mut zip = Vec::new();
    response
        .take(MAX_ZIP_BYTES + 1)
        .read_to_end(&mut zip)
        .map_err(|_| "Could not read plugin archive".to_owned())?;
    if zip.len() as u64 > MAX_ZIP_BYTES {
        return Err("Plugin archive exceeds 32 MiB".into());
    }
    Ok(zip)
}

fn verify_archive(bytes: &[u8], expected_sha256: &str) -> Result<(), String> {
    if bytes.len() as u64 > MAX_ZIP_BYTES {
        return Err("Plugin archive exceeds 32 MiB".into());
    }
    if format!("{:x}", Sha256::digest(bytes)) != expected_sha256 {
        return Err("Plugin archive SHA-256 differs".into());
    }
    Ok(())
}

pub(super) fn install_community(root: &Path, package: &CommunityPackage) -> Result<(), String> {
    if !package.supports_current_platform() {
        return Err("此音源不支持当前平台".into());
    }
    if !valid_id(&package.id)
        || !portable_component(&package.id)
        || package.version.len() > 128
        || parse_version(&package.version).is_err()
        || package.sha256.len() != 64
        || !package
            .sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err("Invalid community package metadata".into());
    }
    let url = community_url(&package.url)?;
    fs::create_dir_all(root).map_err(display)?;
    if already_installed(root, package)? {
        return Ok(());
    }
    let client = download_client()
        .redirect(Policy::custom(|attempt| {
            let url = attempt.url();
            let allowed = github_download_origin(url)
                && (url.host_str() != Some("raw.githubusercontent.com")
                    || url.query().is_none() && pinned_raw_archive(url));
            if attempt.previous().len() > 4 || !allowed {
                attempt.error("Plugin archive redirected outside GitHub download hosts")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|error| display(error.without_url()))?;
    let bytes = download_archive(&client, url)?;
    install_community_archive(root, package, &bytes)
}

fn already_installed(root: &Path, package: &CommunityPackage) -> Result<bool, String> {
    let Some(dir) = installed_directory(root, &package.id)? else {
        return Ok(false);
    };
    let same = read_json::<Manifest>(&dir.join("plugin.json"))
        .is_ok_and(|manifest| manifest.id == package.id && manifest.version == package.version);
    if same {
        Ok(true)
    } else {
        Err("此音源的安装目录已被占用或存在其他版本".into())
    }
}

fn community_url(raw: &str) -> Result<Url, String> {
    let invalid = || {
        "Community packages must use a GitHub release, codeload archive, or commit-pinned GitHub ZIP".to_owned()
    };
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if !github_download_origin(&url)
        || url.query().is_some()
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(invalid());
    }
    let segments: Vec<_> = url.path_segments().ok_or_else(invalid)?.collect();
    let valid = match (url.host_str(), segments.as_slice()) {
        (Some("github.com"), [owner, repo, "releases", "download", tag, zip]) => {
            github_repo_part(owner)
                && github_repo_part(repo)
                && !tag.is_empty()
                && zip.ends_with(".zip")
        }
        (
            Some("codeload.github.com"),
            [owner, repo, "zip", tag] | [owner, repo, "zip", "refs", "tags", tag],
        ) => github_repo_part(owner) && github_repo_part(repo) && !tag.is_empty(),
        (Some("raw.githubusercontent.com"), _) => pinned_raw_archive(&url),
        _ => false,
    };
    if !valid {
        return Err(invalid());
    }
    Ok(url)
}

fn pinned_raw_archive(url: &Url) -> bool {
    let Some(segments) = url.path_segments() else {
        return false;
    };
    let segments: Vec<_> = segments.collect();
    let [owner, repo, commit, dirs @ .., zip] = segments.as_slice() else {
        return false;
    };
    github_repo_part(owner)
        && github_repo_part(repo)
        && commit.len() == 40
        && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
        && dirs.iter().all(|dir| !dir.is_empty())
        && zip.ends_with(".zip")
}

fn github_repo_part(text: &str) -> bool {
    !matches!(text, "" | "." | "..")
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn github_download_origin(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "codeload.github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
                    | "raw.githubusercontent.com"
            )
        )
}

fn install_community_archive(
    root: &Path,
    package: &CommunityPackage,
    bytes: &[u8],
) -> Result<(), String> {
    verify_archive(bytes, &package.sha256)?;
    let temp = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(root)
        .map_err(display)?;
    let plugin_dir = unpack(bytes, temp.path())?;
    preflight(&plugin_dir, package)?;

    let _guard = INSTALLING
        .lock()
        .map_err(|_| "Plugin installer is unavailable".to_owned())?;
    if !already_installed(root, package)? {
        fs::rename(plugin_dir, root.join(&package.id)).map_err(display)?;
    }
    Ok(())
}

fn parse_version(raw: &str) -> Result<Version, semver::Error> {
    Version::parse(raw.strip_prefix('v').unwrap_or(raw))
}

fn preflight(plugin_dir: &Path, package: &CommunityPackage) -> Result<(), String> {
    #[derive(Deserialize)]
    struct CommunityManifest {
        #[serde(flatten)]
        base: Manifest,
        #[serde(rename = "minAppVersion")]
        min_app_version: Option<String>,
        playback: Option<String>,
    }

    let root = plugin_dir.canonicalize().map_err(display)?;
    let manifest: CommunityManifest = read_json(&root.join("plugin.json"))?;
    if manifest.base.id != package.id || manifest.base.version != package.version {
        return Err("Community archive identifier or version differs".into());
    }
    if manifest.base.name.trim().is_empty()
        || !matches!(manifest.playback.as_deref(), None | Some("" | "stream"))
    {
        return Err("Plugin manifest is incompatible with local stream playback".into());
    }
    if let Some(minimum) = manifest.min_app_version.as_deref() {
        let minimum = parse_version(minimum)
            .map_err(|_| "Invalid minimum MyGo plugin host version".to_owned())?;
        if minimum.cmp_precedence(&MYGO_PLUGIN_BASELINE).is_gt() {
            return Err("Plugin requires a newer MyGo plugin host".into());
        }
    }

    let entry = root
        .join(manifest.base.main)
        .canonicalize()
        .map_err(display)?;
    if !entry.starts_with(&root)
        || !entry.is_file()
        || !matches!(
            entry.extension().and_then(std::ffi::OsStr::to_str),
            Some("js" | "mjs")
        )
    {
        return Err("Plugin entry must be a JavaScript file inside its archive".into());
    }
    let mut source = Vec::new();
    fs::File::open(entry)
        .map_err(display)?
        .take(MAX_ENTRY_BYTES + 1)
        .read_to_end(&mut source)
        .map_err(display)?;
    if source.len() as u64 > MAX_ENTRY_BYTES {
        return Err("Plugin script exceeds 4 MiB".into());
    }
    thread::Builder::new()
        .name("community-plugin-preflight".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || check_module(&source))
        .map_err(display)?
        .join()
        .map_err(|_| "Plugin validation stopped".to_owned())?
}

fn check_module(source: &[u8]) -> Result<(), String> {
    let mut context = Context::builder()
        .module_loader(Rc::new(IdleModuleLoader))
        .build()
        .map_err(display)?;
    let module = Module::parse(Source::from_bytes(source), None, &mut context).map_err(display)?;
    let loaded = module.load(&mut context);
    context.run_jobs().map_err(display)?;
    if !matches!(loaded.state(), PromiseState::Fulfilled(_)) {
        return Err("Plugin imports modules that this host cannot load".into());
    }
    module.link(&mut context).map_err(display)?;
    let namespace = module.namespace(&mut context);
    let exports = namespace.own_property_keys(&mut context).map_err(display)?;
    if !exports.iter().any(|key| matches!(key, boa_engine::property::PropertyKey::String(name) if name.to_std_string_escaped() == "stream")) {
        return Err("Plugin has no stream export".into());
    }
    Ok(())
}

fn portable_component(name: &str) -> bool {
    if name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | '\\' | '"' | '<' | '>' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn unpack(bytes: &[u8], destination: &Path) -> Result<PathBuf, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(display)?;
    let container = destination.join("plugin");
    fs::create_dir(&container).map_err(display)?;
    if zip.len() > 10_000 {
        return Err("Too many entries in plugin archive".into());
    }
    let mut remaining = MAX_EXPANDED_BYTES;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(display)?;
        if file.is_symlink() {
            return Err("Symbolic link in plugin ZIP".into());
        }
        let name = file.enclosed_name().ok_or("Invalid path in plugin ZIP")?;
        if !file
            .name()
            .split('/')
            .filter(|name| !name.is_empty())
            .all(portable_component)
        {
            return Err("Invalid path in plugin ZIP".into());
        }
        let path = container.join(name);
        if file.is_dir() {
            fs::create_dir_all(path).map_err(display)?;
            continue;
        }

        let parent = path.parent().ok_or("Plugin ZIP entry has no parent")?;
        fs::create_dir_all(parent).map_err(display)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(display)?;
        let size = io::copy(&mut file.take(remaining + 1), &mut output).map_err(display)?;
        remaining = remaining
            .checked_sub(size)
            .ok_or("Expanded plugin archive exceeds 128 MiB")?;
    }

    if container.join("plugin.json").is_file() {
        return Ok(container);
    }
    let mut dirs = fs::read_dir(&container)
        .map_err(display)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("plugin.json").is_file());
    match (dirs.next(), dirs.next()) {
        (Some(dir), None) => Ok(dir),
        _ => Err("Plugin ZIP contains no unambiguous plugin.json".into()),
    }
}

#[cfg(test)]
pub(super) fn test_archives(
    archive_root: &Path,
    plugin_root: &Path,
) -> Result<Vec<Provider>, String> {
    let mut sources = std::collections::BTreeSet::new();
    for entry in fs::read_dir(archive_root).map_err(display)? {
        let path = entry.map_err(display)?.path();
        if path.extension().and_then(std::ffi::OsStr::to_str) != Some("zip") {
            continue;
        }
        let archive = fs::read(path).map_err(display)?;
        let digest = format!("{:x}", Sha256::digest(&archive));
        let Some(starter) = STARTERS.iter().find(|starter| starter.sha256 == digest) else {
            continue;
        };
        let temp = tempfile::Builder::new()
            .prefix(".install-")
            .tempdir_in(plugin_root)
            .map_err(display)?;
        let extracted = unpack(&archive, temp.path())?;
        let manifest: Manifest = read_json(&extracted.join("plugin.json"))?;
        if manifest.id != starter.id || manifest.version != starter.version {
            return Err(format!("wrong version of {}", starter.id));
        }
        fs::rename(extracted, plugin_root.join(starter.id)).map_err(display)?;
        sources.insert(starter.id);
    }
    if sources.len() != STARTERS.len() {
        return Err(format!(
            "Found {}/{} pinned archives",
            sources.len(),
            STARTERS.len()
        ));
    }
    STARTERS
        .iter()
        .map(|starter| {
            Provider::load(plugin_root, &plugin_root.join(starter.id))
                .map_err(|error| format!("{}: {error}", starter.id))
        })
        .collect()
}

#[cfg(test)]
mod community_tests {
    use super::*;
    use std::io::Write;

    fn archive(id: &str, version: &str, entry: &str, extra: serde_json::Value) -> Vec<u8> {
        let mut manifest =
            serde_json::json!({"id":id,"name":"Local Fixture","version":version,"main":"entry.js"});
        manifest
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let mut file = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        file.start_file("fixture/plugin.json", options).unwrap();
        file.write_all(&serde_json::to_vec(&manifest).unwrap())
            .unwrap();
        file.start_file("fixture/entry.js", options).unwrap();
        file.write_all(entry.as_bytes()).unwrap();
        file.finish().unwrap().into_inner()
    }

    fn package(bytes: &[u8]) -> CommunityPackage {
        CommunityPackage {
            id: "community-fixture".into(),
            version: "1.0.0".into(),
            url: "https://github.com/example/fixture/releases/download/v1.0.0/plugin.zip".into(),
            sha256: format!("{:x}", Sha256::digest(bytes)),
            platforms: vec!["windows".into(), "android".into()],
        }
    }

    #[test]
    fn community_commits_exact_archive_without_evaluating_it_or_touching_saved_settings() {
        let root = tempfile::tempdir().unwrap();
        let settings_dir = root.path().join(".data/community-fixture");
        fs::create_dir_all(&settings_dir).unwrap();
        let settings = settings_dir.join("settings.json");
        fs::write(&settings, br#"{"account":"preserved"}"#).unwrap();

        let entry = "throw new Error('must not run during install'); export function stream() {}";
        let bytes = archive(
            "community-fixture",
            "1.0.0",
            entry,
            serde_json::json!({"minAppVersion":"0.1.8"}),
        );
        let pkg = package(&bytes);
        install_community_archive(root.path(), &pkg, &bytes).unwrap();
        let installed = root.path().join("community-fixture/entry.js");
        assert_eq!(fs::read_to_string(&installed).unwrap(), entry);
        assert_eq!(
            fs::read_to_string(&settings).unwrap(),
            r#"{"account":"preserved"}"#
        );

        let second = archive(
            "community-fixture",
            "1.0.0",
            "export function stream() {}",
            serde_json::json!({}),
        );
        install_community_archive(root.path(), &package(&second), &second).unwrap();
        assert_eq!(fs::read_to_string(&installed).unwrap(), entry);
        let conflicting = archive(
            "community-fixture",
            "2.0.0",
            "export function stream() {}",
            serde_json::json!({}),
        );
        let mut target = package(&conflicting);
        target.version = "2.0.0".into();
        assert!(install_community_archive(root.path(), &target, &conflicting).is_err());
        assert_eq!(fs::read_to_string(&installed).unwrap(), entry);
    }

    #[test]
    fn community_rejects_wrong_digest_identity_or_incompatible_modules() {
        let root = tempfile::tempdir().unwrap();
        let stream = "export function stream() {}";
        let version = "1.0.0";
        let valid = archive("community-fixture", version, stream, serde_json::json!({}));
        let mut wrong_digest = package(&valid);
        wrong_digest.sha256 = "0".repeat(64);
        assert!(
            install_community_archive(root.path(), &wrong_digest, &valid)
                .unwrap_err()
                .contains("SHA-256")
        );

        for bytes in [
            archive("different-id", version, stream, serde_json::json!({})),
            archive("community-fixture", "2.0.0", stream, serde_json::json!({})),
            archive(
                "community-fixture",
                version,
                stream,
                serde_json::json!({"minAppVersion":"9.2.0"}),
            ),
            archive(
                "community-fixture",
                version,
                stream,
                serde_json::json!({"main":"../entry.js"}),
            ),
            archive(
                "community-fixture",
                version,
                stream,
                serde_json::json!({"playback":"remote"}),
            ),
            archive(
                "community-fixture",
                version,
                "import 'https://example.invalid/file.js'; export function stream() {}",
                serde_json::json!({}),
            ),
            archive(
                "community-fixture",
                version,
                "export function stream( {}",
                serde_json::json!({}),
            ),
        ] {
            assert!(install_community_archive(root.path(), &package(&bytes), &bytes).is_err());
        }
        assert!(root.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn community_download_origin_is_limited_to_github_release_and_codeload() {
        for allowed in [
            "https://github.com/example/fixture/releases/download/v1.0.0/plugin.zip",
            "https://codeload.github.com/example/fixture/zip/refs/tags/v1.0.0",
            "https://codeload.github.com/example/fixture/zip/3306b9a8d2f3ab6a3b514950b14afa927c7e3574",
            "https://raw.githubusercontent.com/example/fixture/3306b9a8d2f3ab6a3b514950b14afa927c7e3574/music/released.zip",
        ] {
            assert!(community_url(allowed).is_ok(), "{allowed}");
        }
        for forbidden in [
            "http://github.com/example/fixture/releases/download/v1.0.0/plugin.zip",
            "https://user@github.com/example/fixture/releases/download/v1.0.0/plugin.zip",
            "https://github.com:444/example/fixture/releases/download/v1.0.0/plugin.zip",
            "https://github.com.example.invalid/example/fixture/releases/download/v1.0.0/plugin.zip",
            "https://github.com/example/fixture/releases/download/v1.0.0/plugin.zip?token=secret",
            "https://github.com/example/fixture/zip/refs/tags/v1.0.0",
            "https://raw.githubusercontent.com/example/fixture/HEAD/plugin.zip",
            "https://raw.githubusercontent.com/example/fixture/3306b9a8d2f3ab6a3b514950b14afa927c7e3574/music/released.js",
        ] {
            assert!(community_url(forbidden).is_err(), "{forbidden}");
        }
    }

    #[test]
    #[ignore = "downloads three pinned community plugin archives from GitHub"]
    fn live_core_community_sources_install_and_load() {
        #[derive(serde::Deserialize)]
        struct Source {
            package: Option<CommunityPackage>,
        }

        let root = tempfile::tempdir().unwrap();
        let ids = ["kuwo", "qianqian", "gdstudio"];
        let sources: Vec<Source> =
            serde_json::from_str(include_str!("community_music.json")).unwrap();
        for id in ids {
            let package = sources
                .iter()
                .filter_map(|source| source.package.as_ref())
                .find(|package| package.id == id)
                .unwrap();
            Provider::install_community(root.path(), package)
                .unwrap_or_else(|error| panic!("{id}: {error}"));
        }
        let plugins = Provider::discover(root.path()).unwrap();
        for id in ids {
            let plugin = plugins
                .iter()
                .find(|plugin| plugin.id == id)
                .unwrap_or_else(|| panic!("{id} did not load in the sandbox"));
            assert!(plugin.can("search") && plugin.can("stream"), "{id}");
        }
    }
}
