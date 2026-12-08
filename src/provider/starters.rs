use std::{
    fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
    time::Duration,
};

use reqwest::blocking::Client;
use sha2::{Digest, Sha256};

use super::{Manifest, Provider, display, read_json};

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
static INSTALLING: Mutex<()> = Mutex::new(());

pub(super) fn install(root: &Path) -> Vec<String> {
    let Ok(_guard) = INSTALLING.lock() else {
        return vec!["Starter installer is unavailable".into()];
    };
    let state = root.join(".android-starter-sources");
    if let Err(error) = fs::create_dir_all(&state) {
        return vec![display(error)];
    }
    let client = Client::builder()
        .user_agent("mygo-music-rust")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .https_only(true)
        .build();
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
    let response = client
        .get(starter.url)
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|error| display(error.without_url()))?;
    let mut zip = Vec::new();
    response
        .take(MAX_ZIP_BYTES + 1)
        .read_to_end(&mut zip)
        .map_err(display)?;
    if zip.len() as u64 > MAX_ZIP_BYTES {
        return Err("Starter archive exceeds 32 MiB".into());
    }
    if format!("{:x}", Sha256::digest(&zip)) != starter.sha256 {
        return Err("Starter archive SHA-256 differs".into());
    }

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
    if root.join(id).try_exists().map_err(display)? {
        return Ok(true);
    }
    for entry in fs::read_dir(root).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if read_json::<Manifest>(&entry.path().join("plugin.json"))
            .is_ok_and(|manifest| manifest.id == id)
        {
            return Ok(true);
        }
    }
    Ok(false)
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
        if file.name().contains([':', '\\']) {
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
