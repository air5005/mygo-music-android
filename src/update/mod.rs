mod release;

#[cfg(target_os = "windows")]
pub(crate) mod windows;

#[cfg(test)]
mod tests;

use std::{
    fmt, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use release::{GitHubRelease, Repository, Target, release_list};
use reqwest::{
    StatusCode, Url,
    blocking::{Client, ClientBuilder, Response},
    header::{ACCEPT, ACCEPT_ENCODING, CONTENT_TYPE, LINK},
    redirect::Policy,
};
use semver::Version;
use sha2::{Digest, Sha256};

pub use release::{Release, ReleaseList, UpdateAsset};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPOSITORY: &str = match option_env!("MYGO_UPDATE_REPOSITORY") {
    Some(repo) => repo,
    None => "air5005/mygo-music-android",
};

const API_VERSION: &str = "2026-03-10";
const API_MEDIA_TYPE: &str = "application/vnd.github+json";
const BINARY_MEDIA_TYPE: &str = "application/octet-stream";
const MAX_RELEASE_PAGES: usize = 10;
const PAGE_SIZE: usize = 30;
const MAX_PAGE_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const IO_TIMEOUT: Duration = Duration::from_secs(10);

pub struct UpdateClient {
    repository: Repository,
    target: Target,
    version: Version,
    api: Client,
    download: Client,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DownloadProgress {
    pub received: u64,
    pub total: u64,
}

#[derive(Debug)]
pub struct VerifiedDownload {
    path: PathBuf,
    _directory: tempfile::TempDir,
}

#[derive(Clone, Copy)]
pub(crate) struct DownloadSpec<'a> {
    pub name: &'a str,
    pub size: u64,
    pub sha256: Option<&'a [u8; 32]>,
}

impl<'a> From<&'a UpdateAsset> for DownloadSpec<'a> {
    fn from(asset: &'a UpdateAsset) -> Self {
        Self {
            name: asset.name(),
            size: asset.size(),
            sha256: Some(asset.sha256()),
        }
    }
}

impl VerifiedDownload {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Debug)]
pub enum UpdateError {
    Cancelled,
    InvalidConfiguration,
    UnsupportedPlatform,
    InvalidResponse,
    RateLimited,
    HttpStatus(u16),
    Network,
    TimedOut,
    Integrity,
    File(io::Error),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str("已取消下载"),
            Self::InvalidConfiguration => formatter.write_str("更新源或本机版本配置无效"),
            Self::UnsupportedPlatform => formatter.write_str("这个平台没有可用的应用更新包"),
            Self::InvalidResponse => formatter.write_str("GitHub 发布信息格式无效"),
            Self::RateLimited => formatter.write_str("GitHub 更新查询已达请求上限，请稍后再试"),
            Self::HttpStatus(status) => write!(formatter, "GitHub 更新请求失败（HTTP {status}）"),
            Self::Network => formatter.write_str("无法连接 GitHub 更新服务"),
            Self::TimedOut => formatter.write_str("GitHub 更新请求超时"),
            Self::Integrity => formatter.write_str("更新包长度或 SHA-256 校验失败"),
            Self::File(error) => write!(formatter, "无法写入更新包（{error}）"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl UpdateClient {
    pub fn new() -> Result<Self, UpdateError> {
        Ok(Self {
            repository: Repository::parse(REPOSITORY)?,
            target: Target::current().ok_or(UpdateError::UnsupportedPlatform)?,
            version: Version::parse(CURRENT_VERSION)
                .map_err(|_| UpdateError::InvalidConfiguration)?,
            api: client()
                .redirect(Policy::none())
                .build()
                .map_err(network_error)?,
            download: client()
                .redirect(Policy::custom(|attempt| {
                    if attempt.previous().len() > 3 || !trusted_download_url(attempt.url()) {
                        attempt.error("untrusted GitHub asset redirect")
                    } else {
                        attempt.follow()
                    }
                }))
                .no_gzip()
                .no_brotli()
                .no_deflate()
                .build()
                .map_err(network_error)?,
        })
    }

    pub fn check(&self) -> Result<ReleaseList, UpdateError> {
        let deadline = Instant::now() + CHECK_TIMEOUT;
        let mut releases = Vec::new();
        for page in 1..=MAX_RELEASE_PAGES {
            check_deadline(deadline)?;
            let mut url = self.repository.api_releases_url();
            url.query_pairs_mut()
                .append_pair("per_page", &PAGE_SIZE.to_string())
                .append_pair("page", &page.to_string());
            let response = self
                .api
                .get(url)
                .header(ACCEPT, API_MEDIA_TYPE)
                .header("X-GitHub-Api-Version", API_VERSION)
                .send()
                .map_err(network_error)?;
            require_ok(&response)?;
            let next = response
                .headers()
                .get(LINK)
                .and_then(|link| link.to_str().ok())
                .is_some_and(|link| {
                    link.split(',')
                        .any(|entry| entry.split(';').any(|part| part.trim() == "rel=\"next\""))
                });
            let page = read_page(response, deadline)?;
            releases.extend(page);
            if !next {
                return Ok(release_list(
                    releases,
                    &self.repository,
                    self.target,
                    &self.version,
                ));
            }
        }
        Err(UpdateError::InvalidResponse)
    }

    pub fn download(
        &self,
        asset: &UpdateAsset,
        directory: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(DownloadProgress),
    ) -> Result<VerifiedDownload, UpdateError> {
        let deadline = Instant::now() + DOWNLOAD_TIMEOUT;
        check_running(cancel, deadline)?;
        let mut response = self
            .download
            .get(asset.api_url.clone())
            .header(ACCEPT, BINARY_MEDIA_TYPE)
            .header(ACCEPT_ENCODING, "identity")
            .header("X-GitHub-Api-Version", API_VERSION)
            .send()
            .map_err(network_error)?;
        require_ok(&response)?;
        // Anonymous asset requests can return JSON metadata even with the octet-stream Accept value.
        if response.url().host_str() == Some("api.github.com")
            && response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.contains("json"))
        {
            check_running(cancel, deadline)?;
            response = self
                .download
                .get(asset.browser_url.clone())
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .map_err(network_error)?;
            require_ok(&response)?;
        }
        if response
            .content_length()
            .is_some_and(|length| length != asset.size())
        {
            return Err(UpdateError::Integrity);
        }
        let (file, _) = stage_download(
            response,
            asset.into(),
            directory,
            cancel,
            deadline,
            progress,
        )?;
        Ok(file)
    }
}

pub(crate) fn stage_download(
    input: impl Read,
    spec: DownloadSpec<'_>,
    directory: &Path,
    cancel: &AtomicBool,
    deadline: Instant,
    progress: impl FnMut(DownloadProgress),
) -> Result<(VerifiedDownload, [u8; 32]), UpdateError> {
    check_running(cancel, deadline)?;
    let mut parts = Path::new(spec.name).components();
    if !matches!(parts.next(), Some(std::path::Component::Normal(_)))
        || parts.next().is_some()
        || spec.name.contains(['/', '\\', ':'])
        || !(1..=MAX_ASSET_BYTES).contains(&spec.size)
    {
        return Err(UpdateError::Integrity);
    }
    fs::create_dir_all(directory).map_err(UpdateError::File)?;
    let directory = tempfile::Builder::new()
        .prefix("mygo-update-")
        .tempdir_in(directory)
        .map_err(UpdateError::File)?;
    let path = directory.path().join(spec.name);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(UpdateError::File)?;
    let sha256 = verify_copy(input, &mut file, spec, cancel, deadline, progress)?;
    file.sync_all().map_err(UpdateError::File)?;
    check_running(cancel, deadline)?;
    Ok((
        VerifiedDownload {
            path,
            _directory: directory,
        },
        sha256,
    ))
}

fn verify_copy(
    mut input: impl Read,
    output: &mut impl Write,
    spec: DownloadSpec<'_>,
    cancel: &AtomicBool,
    deadline: Instant,
    mut progress: impl FnMut(DownloadProgress),
) -> Result<[u8; 32], UpdateError> {
    let mut count = 0_u64;
    let mut buf = [0_u8; 64 * 1024];
    let mut digest = Sha256::new();
    let mut last_progress = Instant::now();
    let size = spec.size;
    progress(DownloadProgress {
        received: 0,
        total: size,
    });
    loop {
        check_running(cancel, deadline)?;
        let read_limit = (size - count + 1).min(buf.len() as u64) as usize;
        let read = input.read(&mut buf[..read_limit]);
        check_running(cancel, deadline)?;
        let read = read.map_err(read_error)?;
        if read == 0 {
            break;
        }
        count += read as u64;
        if count > size {
            return Err(UpdateError::Integrity);
        }
        output.write_all(&buf[..read]).map_err(UpdateError::File)?;
        digest.update(&buf[..read]);
        if count < size && last_progress.elapsed() >= Duration::from_millis(80) {
            progress(DownloadProgress {
                received: count,
                total: size,
            });
            last_progress = Instant::now();
        }
    }
    let downloaded: [u8; 32] = digest.finalize().into();
    if count != size || spec.sha256.is_some_and(|expected| expected != &downloaded) {
        return Err(UpdateError::Integrity);
    }
    progress(DownloadProgress {
        received: count,
        total: size,
    });
    check_running(cancel, deadline)?;
    Ok(downloaded)
}

fn read_page(mut response: Response, deadline: Instant) -> Result<Vec<GitHubRelease>, UpdateError> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_PAGE_BYTES)
    {
        return Err(UpdateError::InvalidResponse);
    }
    let mut page = Vec::new();
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        check_deadline(deadline)?;
        let size = response.read(&mut chunk).map_err(read_error)?;
        if size == 0 {
            break;
        }
        if page.len() as u64 + size as u64 > MAX_PAGE_BYTES {
            return Err(UpdateError::InvalidResponse);
        }
        page.extend_from_slice(&chunk[..size]);
    }
    serde_json::from_slice(&page).map_err(|_| UpdateError::InvalidResponse)
}

fn require_ok(response: &Response) -> Result<(), UpdateError> {
    let status = response.status();
    let rate_limited = status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::FORBIDDEN
            && response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|value| value == "0");
    if status == StatusCode::OK {
        Ok(())
    } else if rate_limited {
        Err(UpdateError::RateLimited)
    } else {
        Err(UpdateError::HttpStatus(status.as_u16()))
    }
}

fn check_deadline(deadline: Instant) -> Result<(), UpdateError> {
    if Instant::now() >= deadline {
        Err(UpdateError::TimedOut)
    } else {
        Ok(())
    }
}

fn check_running(cancel: &AtomicBool, deadline: Instant) -> Result<(), UpdateError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(UpdateError::Cancelled);
    }
    check_deadline(deadline)
}

fn trusted_download_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some(
                "api.github.com"
                    | "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

fn client() -> ClientBuilder {
    Client::builder()
        .https_only(true)
        .timeout(IO_TIMEOUT)
        .connect_timeout(Duration::from_secs(6))
        .user_agent(concat!("MyGoMusicRust/", env!("CARGO_PKG_VERSION")))
}

fn network_error(error: reqwest::Error) -> UpdateError {
    if error.is_timeout() {
        UpdateError::TimedOut
    } else if error.is_redirect() {
        UpdateError::InvalidResponse
    } else {
        UpdateError::Network
    }
}

fn read_error(error: io::Error) -> UpdateError {
    if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        UpdateError::TimedOut
    } else {
        UpdateError::Network
    }
}
