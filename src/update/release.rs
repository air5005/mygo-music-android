use std::cmp::Ordering;

use reqwest::Url;
use semver::Version;
use serde::Deserialize;

use super::{MAX_ASSET_BYTES, UpdateError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Release {
    pub version: String,
    pub tag: String,
    pub title: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub prerelease: bool,
    pub asset: Option<UpdateAsset>,
    ordering: Version,
    newer_than_current: bool,
}

impl Release {
    pub fn is_newer_than_current(&self) -> bool {
        self.newer_than_current
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReleaseList {
    pub latest: Option<Release>,
    pub history: Vec<Release>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateAsset {
    pub(super) api_url: Url,
    pub(super) browser_url: Url,
    name: String,
    size: u64,
    sha256: [u8; 32],
}

impl UpdateAsset {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }
}

#[derive(Clone, Copy)]
pub(super) enum Target {
    WindowsX64,
    Android,
}

impl Target {
    pub(super) fn current() -> Option<Self> {
        if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Some(Self::WindowsX64)
        } else if cfg!(target_os = "android") {
            Some(Self::Android)
        } else {
            None
        }
    }

    pub(super) const fn asset_suffix(self) -> &'static str {
        match self {
            Self::WindowsX64 => "windows-x64.exe",
            Self::Android => "android.apk",
        }
    }
}

pub(super) struct Repository {
    owner: String,
    name: String,
}

impl Repository {
    pub(super) fn parse(repo: &str) -> Result<Self, UpdateError> {
        let (owner, name) = repo
            .split_once('/')
            .ok_or(UpdateError::InvalidConfiguration)?;
        let valid_owner = !owner.is_empty()
            && owner.len() <= 39
            && owner
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        let valid_name = !matches!(name, "" | "." | "..")
            && name.len() <= 100
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
        if !(valid_owner && valid_name) {
            return Err(UpdateError::InvalidConfiguration);
        }
        Ok(Self {
            owner: owner.into(),
            name: name.into(),
        })
    }

    pub(super) fn api_releases_url(&self) -> Url {
        self.url(
            "https://api.github.com/",
            &["repos", &self.owner, &self.name, "releases"],
        )
    }

    fn asset_api_url(&self, asset_id: u64) -> Url {
        self.url(
            "https://api.github.com/",
            &[
                "repos",
                &self.owner,
                &self.name,
                "releases",
                "assets",
                &asset_id.to_string(),
            ],
        )
    }

    fn asset_download_url(&self, tag: &str, name: &str) -> Url {
        self.url(
            "https://github.com/",
            &[&self.owner, &self.name, "releases", "download", tag, name],
        )
    }

    fn url(&self, base: &str, segments: &[&str]) -> Url {
        let mut url = Url::parse(base).expect("fixed GitHub origin");
        url.path_segments_mut()
            .expect("GitHub HTTP URL with path")
            .extend(segments);
        url
    }
}

#[derive(Deserialize)]
pub(super) struct GitHubRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    id: u64,
    name: String,
    size: u64,
    state: String,
    digest: Option<String>,
}

pub(super) fn release_list(
    raw: Vec<GitHubRelease>,
    repository: &Repository,
    target: Target,
    current: &Version,
) -> ReleaseList {
    let mut history = raw
        .into_iter()
        .filter_map(|release| map_release(release, repository, target, current))
        .collect::<Vec<_>>();
    history.sort_by(|left, right| {
        right
            .ordering
            .cmp_precedence(&left.ordering)
            .then_with(|| right.published_at.cmp(&left.published_at))
            .then_with(|| left.tag.cmp(&right.tag))
    });
    history.dedup_by(|left, right| left.tag == right.tag);
    let latest = history
        .iter()
        .find(|release| {
            !release.prerelease && release.is_newer_than_current() && release.asset.is_some()
        })
        .cloned();
    ReleaseList { latest, history }
}

fn map_release(
    raw: GitHubRelease,
    repo: &Repository,
    target: Target,
    current: &Version,
) -> Option<Release> {
    if raw.draft || raw.tag_name.len() > 160 {
        return None;
    }
    let parsed = Version::parse(raw.tag_name.strip_prefix('v').unwrap_or(&raw.tag_name)).ok()?;
    let version = parsed.to_string();
    let prefix = format!("mygo-music-rust-{version}-");
    let is_rust_release = raw.assets.iter().any(|asset| {
        asset.state == "uploaded"
            && asset.name.strip_prefix(&prefix).is_some_and(|suffix| {
                suffix == Target::WindowsX64.asset_suffix()
                    || suffix == Target::Android.asset_suffix()
            })
    });
    if !is_rust_release {
        return None;
    }
    let expected = format!("{prefix}{}", target.asset_suffix());
    let name = raw.name.unwrap_or_default();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = text(&name, 160);
    let title = if name.is_empty() {
        raw.tag_name.clone()
    } else {
        name
    };
    let body = raw
        .body
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let published_at = raw
        .published_at
        .map(|value| text(&value, 40))
        .filter(|value| !value.is_empty());
    let mut matching = raw
        .assets
        .iter()
        .filter(|asset| asset.name == expected && asset.state == "uploaded");
    let asset = matching
        .next()
        .filter(|_| matching.next().is_none())
        .and_then(|asset| map_asset(asset, repo, &raw.tag_name, expected));
    Some(Release {
        version,
        tag: raw.tag_name,
        title,
        notes: text(&body, 8192),
        published_at,
        prerelease: raw.prerelease || !parsed.pre.is_empty(),
        asset,
        newer_than_current: parsed.cmp_precedence(current) == Ordering::Greater,
        ordering: parsed,
    })
}

fn map_asset(raw: &GitHubAsset, repo: &Repository, tag: &str, name: String) -> Option<UpdateAsset> {
    if raw.id == 0 || raw.size == 0 || raw.size > MAX_ASSET_BYTES {
        return None;
    }
    let hex = raw.digest.as_deref()?.strip_prefix("sha256:")?;
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return None;
    }
    let mut sha256 = [0; 32];
    for (index, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(UpdateAsset {
        api_url: repo.asset_api_url(raw.id),
        browser_url: repo.asset_download_url(tag, &name),
        name,
        size: raw.size,
        sha256,
    })
}

fn text(text: &str, max_chars: usize) -> String {
    let mut chars = text
        .trim()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
    let mut result = chars.by_ref().take(max_chars).collect::<String>();
    if chars.next().is_some() {
        result.pop();
        result.push('…');
    }
    result
}
