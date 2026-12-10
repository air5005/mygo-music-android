mod installation;
#[cfg(test)]
mod tests;

use std::{
    fmt,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::Engine;
use reqwest::{
    StatusCode, Url,
    blocking::{Client, Response},
    header::{ACCEPT, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HeaderMap},
    redirect::Policy,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::update::{
    DOWNLOAD_TIMEOUT, DownloadProgress, DownloadSpec, MAX_ASSET_BYTES, UpdateError,
    VerifiedDownload, stage_download,
};

use installation::{INSTALLATION_DOWNLOADS, INSTALLATION_UPDATES};
pub(crate) use installation::{Installation, InstallationStatus, InstallationVault};

pub(crate) const ORIGIN: &str = match option_env!("MYGO_LICENSE_ORIGIN") {
    Some(origin) => origin,
    None => "https://license.yaochuhong.ccwu.cc",
};
const APP_ID: &str = "mygo-music-rust";
const CHANNEL: &str = "private";
const ACCOUNT_DOWNLOADS: &str = "/api/downloads/";
const MAX_JSON_BYTES: usize = 256 * 1024;
const JSON_TIMEOUT: Duration = Duration::from_secs(25);
const BINARY: &str = "application/octet-stream";

pub struct AuthorizationClient {
    origin: Url,
    target: Target,
    client: Client,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoginChannel {
    Email,
    Sms,
}

impl LoginChannel {
    fn key(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Sms => "sms",
        }
    }
}

#[derive(Clone)]
pub struct Challenge {
    id: String,
}

#[derive(Clone)]
pub struct Session {
    token: String,
    expires_at: u64,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// `expires_at` is the Unix time in seconds.
    pub fn from_parts(token: String, expires_at: u64) -> Result<Self, AuthError> {
        if !valid_secret(&token) || expires_at == 0 {
            return Err(AuthError::InvalidResponse);
        }
        Ok(Self { token, expires_at })
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }
    pub fn is_expired(&self) -> bool {
        unix_now() >= self.expires_at
    }
}

#[derive(Clone)]
pub struct Team {
    pub id: String,
    pub name: String,
}

#[derive(Clone)]
pub struct Profile {
    pub account_label: String,
    pub teams: Vec<Team>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PrivateRelease {
    pub id: String,
    pub version: String,
    pub build: u64,
    pub published_at: Option<String>,
}

#[derive(Clone)]
pub struct PrivateUpdate {
    pub allowed: bool,
    pub reason: String,
    pub release: Option<PrivateRelease>,
    download_url: Option<Url>,
    digest: Option<[u8; 32]>,
    size: Option<u64>,
}

impl PrivateUpdate {
    pub fn has_download(&self) -> bool {
        self.allowed && self.download_url.is_some()
    }
}

impl fmt::Debug for PrivateUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrivateUpdate")
            .field("allowed", &self.allowed)
            .field("reason", &self.reason)
            .field("release", &self.release)
            .field("has_download", &self.has_download())
            .finish()
    }
}

pub struct PrivateDownload {
    pub file: VerifiedDownload,
    pub sha256: [u8; 32],
    pub server_digest_verified: bool,
}

#[derive(Debug)]
pub enum AuthError {
    InvalidConfiguration,
    InvalidInput,
    InvalidResponse,
    SessionExpired,
    UnsupportedPlatform,
    Cancelled,
    Network,
    TimedOut,
    Rejected { status: u16, reason: String },
    NotAuthorized(String),
    ReleaseChanged,
    Integrity,
    File(io::Error),
}

impl AuthError {
    pub fn is_unauthorized(&self) -> bool {
        matches!(
            self,
            Self::SessionExpired | Self::Rejected { status: 401, .. }
        )
    }
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration => f.write_str("授权平台地址无效"),
            Self::InvalidInput => f.write_str("请输入有效的邮箱、手机号或六位验证码"),
            Self::InvalidResponse => f.write_str("授权平台返回的数据无效"),
            Self::SessionExpired => f.write_str("登录已过期，请重新登录"),
            Self::UnsupportedPlatform => f.write_str("当前平台没有授权更新包"),
            Self::Cancelled => f.write_str("已取消授权更新下载"),
            Self::Network => f.write_str("无法连接授权平台"),
            Self::TimedOut => f.write_str("授权平台请求超时"),
            Self::Rejected { status: 401, .. } => f.write_str("授权平台需要重新登录"),
            Self::Rejected { reason, .. } if reason == "invalid_or_expired_code" => {
                f.write_str("验证码错误或已过期")
            }
            Self::Rejected { status: 429, .. } => f.write_str("请求过于频繁，请稍后重试"),
            Self::Rejected { status, reason } => {
                write!(f, "授权平台拒绝请求（HTTP {status}，{reason}）")
            }
            Self::NotAuthorized(reason) => write!(f, "授权下载不可用（{reason}）"),
            Self::ReleaseChanged => f.write_str("授权版本已变更，请重新检查并选择更新"),
            Self::Integrity => f.write_str("授权更新包长度或 SHA-256 校验失败"),
            Self::File(error) => write!(f, "无法保存授权更新包（{error}）"),
        }
    }
}

impl std::error::Error for AuthError {}

#[derive(Clone, Copy)]
enum Target {
    Windows,
    Android,
}

impl Target {
    fn current() -> Result<Self, AuthError> {
        if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Ok(Self::Windows)
        } else if cfg!(target_os = "android") {
            Ok(Self::Android)
        } else {
            Err(AuthError::UnsupportedPlatform)
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Android => "android",
        }
    }
    fn filename(self, version: &str) -> String {
        let suffix = match self {
            Self::Windows => "windows-x64.exe",
            Self::Android => "android.apk",
        };
        format!("mygo-music-rust-{version}-{suffix}")
    }
}

impl AuthorizationClient {
    pub fn new() -> Result<Self, AuthError> {
        Ok(Self {
            origin: parse_origin(ORIGIN)?,
            target: Target::current()?,
            client: http_client(true)?,
        })
    }

    pub fn request_code(
        &self,
        channel: LoginChannel,
        target: &str,
    ) -> Result<Challenge, AuthError> {
        #[derive(Deserialize)]
        struct Reply {
            challenge_id: String,
        }
        let target = target.trim();
        if target.is_empty() || target.len() > 254 || target.chars().any(char::is_control) {
            return Err(AuthError::InvalidInput);
        }
        let reply: Reply = self.exchange(
            "/api/auth/challenges",
            None,
            Some(json!({"channel":channel.key(),"target":target,"purpose":"login"})),
        )?;
        if !valid_identifier(&reply.challenge_id, 128) {
            return Err(AuthError::InvalidResponse);
        }
        Ok(Challenge {
            id: reply.challenge_id,
        })
    }

    pub fn verify(&self, challenge: &Challenge, code: &str) -> Result<Session, AuthError> {
        #[derive(Deserialize)]
        struct Reply {
            token: String,
            expires_in: u64,
        }
        let code = code.trim();
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(AuthError::InvalidInput);
        }
        let reply: Reply = self.exchange(
            "/api/auth/verify",
            None,
            Some(json!({"challenge_id":challenge.id,"code":code,"purpose":"login","client":"app"})),
        )?;
        if reply.expires_in == 0 {
            return Err(AuthError::InvalidResponse);
        }
        let expires_at = unix_now()
            .checked_add(reply.expires_in)
            .ok_or(AuthError::InvalidResponse)?;
        Session::from_parts(reply.token, expires_at)
    }

    pub fn profile(&self, session: &Session) -> Result<Profile, AuthError> {
        #[derive(Deserialize)]
        struct Identity {
            target: String,
        }
        #[derive(Deserialize)]
        struct User {
            id: String,
            identities: Vec<Identity>,
        }
        #[derive(Deserialize)]
        struct WireTeam {
            id: String,
            name: String,
        }
        #[derive(Deserialize)]
        struct Reply {
            user: User,
            teams: Vec<WireTeam>,
        }
        let reply: Reply = self.exchange("/api/me", Some(session), None)?;
        let account_label = reply
            .user
            .identities
            .first()
            .map_or(&reply.user.id, |identity| &identity.target);
        let account_label = display_text(account_label, 254).ok_or(AuthError::InvalidResponse)?;
        let mut teams = Vec::with_capacity(reply.teams.len());
        for team in reply.teams {
            if !valid_identifier(&team.id, 128) {
                return Err(AuthError::InvalidResponse);
            }
            let name = display_text(&team.name, 160).ok_or(AuthError::InvalidResponse)?;
            teams.push(Team { id: team.id, name });
        }
        Ok(Profile {
            account_label,
            teams,
        })
    }

    pub fn logout(&self, session: &Session) -> Result<(), AuthError> {
        self.exchange::<Value>("/api/auth/logout", Some(session), Some(json!({})))
            .map(|_| ())
    }

    pub fn check(
        &self,
        session: &Session,
        team_id: &str,
        current_build: u64,
    ) -> Result<PrivateUpdate, AuthError> {
        if !valid_identifier(team_id, 128) || i64::try_from(current_build).is_err() {
            return Err(AuthError::InvalidInput);
        }
        let reply = self.exchange("/api/apps/updates", Some(session), Some(json!({
            "team_id":team_id,"app_id":APP_ID,"platform":self.target.key(),"channel":CHANNEL,"current_build":current_build,
        })))?;
        read_update(
            reply,
            &self.origin,
            self.target,
            current_build,
            ACCOUNT_DOWNLOADS,
        )
    }

    pub(crate) fn check_installation_update(
        &self,
        installation: &Installation,
        current_build: u64,
    ) -> Result<PrivateUpdate, AuthError> {
        if i64::try_from(current_build).is_err() {
            return Err(AuthError::InvalidInput);
        }
        let reply = self.exchange_with_bearer(
            INSTALLATION_UPDATES,
            Some(installation.approved_credential()?),
            Some(json!({"current_build":current_build})),
        )?;
        read_update(
            reply,
            &self.origin,
            self.target,
            current_build,
            INSTALLATION_DOWNLOADS,
        )
    }

    pub(crate) fn query_jamendo(
        &self,
        installation: &Installation,
        request: Value,
    ) -> Result<Value, AuthError> {
        self.exchange_with_limit(
            "/api/apps/mygo-music-rust/installation/jamendo",
            Some(installation.approved_credential()?),
            Some(request),
            4 * 1024 * 1024,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "an authorized transfer binds the account, team, build, release, staging path, and progress controls"
    )]
    pub fn download(
        &self,
        session: &Session,
        team_id: &str,
        current_build: u64,
        selected: &PrivateRelease,
        directory: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(DownloadProgress),
    ) -> Result<PrivateDownload, AuthError> {
        self.download_checked(selected, directory, cancel, progress, None, || {
            self.check(session, team_id, current_build)
        })
    }

    pub(crate) fn download_installation_update(
        &self,
        installation: &Installation,
        current_build: u64,
        selected: &PrivateRelease,
        directory: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(DownloadProgress),
    ) -> Result<PrivateDownload, AuthError> {
        self.download_checked(
            selected,
            directory,
            cancel,
            progress,
            Some(installation.approved_credential()?),
            || self.check_installation_update(installation, current_build),
        )
    }

    fn download_checked(
        &self,
        selected: &PrivateRelease,
        directory: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(DownloadProgress),
        download_credential: Option<&str>,
        check: impl FnOnce() -> Result<PrivateUpdate, AuthError>,
    ) -> Result<PrivateDownload, AuthError> {
        let deadline = Instant::now() + DOWNLOAD_TIMEOUT;
        let recheck = check_download_cancel(cancel).and_then(|()| check());
        check_download_cancel(cancel)?;
        let recheck = recheck?;
        if !recheck.allowed {
            return Err(AuthError::NotAuthorized(recheck.reason));
        }
        let release = recheck.release.as_ref().ok_or(AuthError::InvalidResponse)?;
        if (
            selected.id.as_str(),
            selected.build,
            selected.version.as_str(),
        ) != (release.id.as_str(), release.build, release.version.as_str())
        {
            return Err(AuthError::ReleaseChanged);
        }
        let url = recheck
            .download_url
            .ok_or(AuthError::NotAuthorized(recheck.reason))?;
        // Account download tickets are self-contained. The device endpoint additionally
        // requires its credential and accepts it only on the checked device download URL.
        let mut request = self
            .client
            .get(url)
            .header(ACCEPT, BINARY)
            .header(ACCEPT_ENCODING, "identity");
        if let Some(credential) = download_credential {
            request = request.bearer_auth(credential);
        }
        let response = request.send().map_err(network_error);
        check_download_cancel(cancel)?;
        let response = require_ok(response?)?;
        let size = binary_size(response.headers())?;
        if recheck.size.is_some_and(|expected| expected != size) {
            return Err(AuthError::Integrity);
        }
        let digest = merge_digests([recheck.digest, content_digest(response.headers())?])?;
        let filename = self.target.filename(&release.version);
        let spec = DownloadSpec {
            name: &filename,
            size,
            sha256: digest.as_ref(),
        };
        let (file, sha256) = stage_download(response, spec, directory, cancel, deadline, progress)
            .map_err(download_error)?;
        Ok(PrivateDownload {
            file,
            sha256,
            server_digest_verified: digest.is_some(),
        })
    }

    fn exchange<T: DeserializeOwned>(
        &self,
        path: &str,
        session: Option<&Session>,
        body: Option<Value>,
    ) -> Result<T, AuthError> {
        if session.is_some_and(Session::is_expired) {
            return Err(AuthError::SessionExpired);
        }
        self.exchange_with_bearer(path, session.map(Session::token), body)
    }

    fn exchange_with_bearer<T: DeserializeOwned>(
        &self,
        path: &str,
        bearer: Option<&str>,
        body: Option<Value>,
    ) -> Result<T, AuthError> {
        self.exchange_with_limit(path, bearer, body, MAX_JSON_BYTES)
    }

    fn exchange_with_limit<T: DeserializeOwned>(
        &self,
        path: &str,
        bearer: Option<&str>,
        body: Option<Value>,
        max_bytes: usize,
    ) -> Result<T, AuthError> {
        let url = self
            .origin
            .join(path)
            .map_err(|_| AuthError::InvalidConfiguration)?;
        let mut request = if let Some(body) = body {
            self.client.post(url).json(&body)
        } else {
            self.client.get(url)
        };
        request = request
            .header(ACCEPT, "application/json")
            .header(ACCEPT_ENCODING, "identity");
        if let Some(bearer) = bearer {
            request = request.bearer_auth(bearer);
        }
        read_json_with_limit(
            require_ok(request.send().map_err(network_error)?)?,
            max_bytes,
        )
    }
}

fn check_download_cancel(cancel: &AtomicBool) -> Result<(), AuthError> {
    if cancel.load(Ordering::Relaxed) {
        Err(AuthError::Cancelled)
    } else {
        Ok(())
    }
}

#[derive(Deserialize)]
struct WireUpdate {
    allowed: bool,
    reason: String,
    release: Option<WireRelease>,
    download_url: Option<String>,
    sha256: Option<String>,
    download_sha256: Option<String>,
    download_size: Option<u64>,
}

#[derive(Deserialize)]
struct WireRelease {
    id: String,
    version: String,
    build: u64,
    platform: String,
    channel: String,
    app_id: Option<String>,
    published_at: Option<String>,
    sha256: Option<String>,
    asset_sha256: Option<String>,
    asset_size: Option<u64>,
}

fn read_update(
    reply: WireUpdate,
    origin: &Url,
    target: Target,
    current_build: u64,
    download_prefix: &str,
) -> Result<PrivateUpdate, AuthError> {
    if !valid_reason(&reply.reason) {
        return Err(AuthError::InvalidResponse);
    }
    if !reply.allowed {
        return Ok(PrivateUpdate {
            allowed: false,
            reason: reply.reason,
            release: None,
            download_url: None,
            digest: None,
            size: None,
        });
    }
    let release = reply.release.ok_or(AuthError::InvalidResponse)?;
    if !valid_identifier(&release.id, 128)
        || release.build <= current_build
        || i64::try_from(release.build).is_err()
        || release.platform != target.key()
        || release.channel != CHANNEL
        || release.app_id.as_deref().is_some_and(|app| app != APP_ID)
        || release.version.len() > 128
        || semver::Version::parse(&release.version).is_err()
    {
        return Err(AuthError::InvalidResponse);
    }
    let download_url = reply
        .download_url
        .as_deref()
        .map(|url| ticket_url(origin, download_prefix, &release.id, url))
        .transpose()?;
    let digest = merge_digests([
        hex_digest(reply.sha256.as_deref())?,
        hex_digest(reply.download_sha256.as_deref())?,
        hex_digest(release.sha256.as_deref())?,
        hex_digest(release.asset_sha256.as_deref())?,
    ])?;
    if let (Some(a), Some(b)) = (reply.download_size, release.asset_size)
        && a != b
    {
        return Err(AuthError::Integrity);
    }
    let size = reply.download_size.or(release.asset_size);
    if size.is_some_and(|value| !(1..=MAX_ASSET_BYTES).contains(&value)) {
        return Err(AuthError::Integrity);
    }
    Ok(PrivateUpdate {
        allowed: true,
        reason: reply.reason,
        download_url,
        digest,
        size,
        release: Some(PrivateRelease {
            id: release.id,
            version: release.version,
            build: release.build,
            published_at: release
                .published_at
                .as_deref()
                .and_then(|value| display_text(value, 40)),
        }),
    })
}

fn parse_origin(value: &str) -> Result<Url, AuthError> {
    let url = Url::parse(value).map_err(|_| AuthError::InvalidConfiguration)?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AuthError::InvalidConfiguration);
    }
    Ok(url)
}

fn ticket_url(
    origin: &Url,
    download_prefix: &str,
    release: &str,
    raw: &str,
) -> Result<Url, AuthError> {
    let expected_path = format!("{}{release}", download_prefix.trim_start_matches('/'));
    let (path, query) = raw
        .strip_prefix(origin.scheme())
        .and_then(|url| url.strip_prefix("://"))
        .and_then(|value| value.split_once('/'))
        .and_then(|(_, rest)| rest.split_once('?'))
        .ok_or(AuthError::InvalidResponse)?;
    let secret = query
        .strip_prefix("ticket=")
        .ok_or(AuthError::InvalidResponse)?;
    let url = Url::parse(raw).map_err(|_| AuthError::InvalidResponse)?;
    if path != expected_path
        || !valid_secret(secret)
        || url.origin() != origin.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(AuthError::InvalidResponse);
    }
    Ok(url)
}

fn binary_size(headers: &HeaderMap) -> Result<u64, AuthError> {
    let encoding = headers.get(CONTENT_ENCODING);
    if encoding.is_some_and(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity")) {
        return Err(AuthError::Integrity);
    }
    let mime = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::trim);
    if !matches!(
        mime,
        Some(
            BINARY
                | "application/vnd.android.package-archive"
                | "application/vnd.microsoft.portable-executable"
        )
    ) {
        return Err(AuthError::InvalidResponse);
    }
    let mut sizes = headers.get_all(CONTENT_LENGTH).iter();
    let size = sizes
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or(AuthError::Integrity)?;
    if sizes.next().is_some() || !(1..=MAX_ASSET_BYTES).contains(&size) {
        return Err(AuthError::Integrity);
    }
    Ok(size)
}

fn content_digest(headers: &HeaderMap) -> Result<Option<[u8; 32]>, AuthError> {
    if !headers.contains_key("content-digest") {
        return Ok(None);
    }
    let mut found = None;
    for header in headers.get_all("content-digest").iter() {
        let text = header.to_str().map_err(|_| AuthError::Integrity)?;
        for member in text.split(',') {
            let (algorithm, data) = member.trim().split_once('=').ok_or(AuthError::Integrity)?;
            let algorithm = algorithm.trim();
            if algorithm.is_empty()
                || !algorithm.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'_' | b'.' | b'*')
                })
            {
                return Err(AuthError::Integrity);
            }
            let data = data
                .trim()
                .strip_prefix(':')
                .and_then(|data| data.strip_suffix(':'))
                .ok_or(AuthError::Integrity)?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|_| AuthError::Integrity)?;
            if algorithm == "sha-256" {
                if found.is_some() {
                    return Err(AuthError::Integrity);
                }
                found = Some(bytes.try_into().map_err(|_| AuthError::Integrity)?);
            }
        }
    }
    found.map(Some).ok_or(AuthError::Integrity)
}

fn hex_digest(raw: Option<&str>) -> Result<Option<[u8; 32]>, AuthError> {
    let Some(raw) = raw else { return Ok(None) };
    let hex = raw.strip_prefix("sha256:").unwrap_or(raw);
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(AuthError::Integrity);
    }
    let mut bytes = [0; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * index..2 * index + 2], 16)
            .map_err(|_| AuthError::Integrity)?;
    }
    Ok(Some(bytes))
}

fn merge_digests(
    digests: impl IntoIterator<Item = Option<[u8; 32]>>,
) -> Result<Option<[u8; 32]>, AuthError> {
    let mut digests = digests.into_iter().flatten();
    let first = digests.next();
    if digests.any(|digest| Some(digest) != first) {
        return Err(AuthError::Integrity);
    }
    Ok(first)
}

fn require_ok(response: Response) -> Result<Response, AuthError> {
    let status = response.status();
    if status == StatusCode::OK {
        return Ok(response);
    }
    let reason = read_json::<Value>(response).ok().and_then(|body| {
        body["error"]
            .as_str()
            .filter(|code| valid_reason(code))
            .map(str::to_owned)
    });
    Err(AuthError::Rejected {
        status: status.as_u16(),
        reason: reason.unwrap_or_else(|| "http_error".into()),
    })
}

fn read_json<T: DeserializeOwned>(response: Response) -> Result<T, AuthError> {
    read_json_with_limit(response, MAX_JSON_BYTES)
}

fn read_json_with_limit<T: DeserializeOwned>(
    mut response: Response,
    max_bytes: usize,
) -> Result<T, AuthError> {
    let deadline = Instant::now() + JSON_TIMEOUT;
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        return Err(AuthError::InvalidResponse);
    }
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        if Instant::now() >= deadline {
            return Err(AuthError::TimedOut);
        }
        let count = response.read(&mut chunk).map_err(|error| {
            if matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) {
                AuthError::TimedOut
            } else {
                AuthError::Network
            }
        })?;
        if count == 0 {
            break;
        }
        if bytes.len() + count > max_bytes {
            return Err(AuthError::InvalidResponse);
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    serde_json::from_slice(&bytes).map_err(|_| AuthError::InvalidResponse)
}

fn http_client(https_only: bool) -> Result<Client, AuthError> {
    let client = Client::builder()
        .https_only(https_only)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(10))
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .user_agent(concat!("MyGoMusicRust/", env!("CARGO_PKG_VERSION")));
    #[cfg(test)]
    let client = if https_only {
        client
    } else {
        client.no_proxy()
    };
    client.build().map_err(network_error)
}

fn network_error(error: reqwest::Error) -> AuthError {
    if error.is_timeout() {
        AuthError::TimedOut
    } else {
        AuthError::Network
    }
}

fn download_error(error: UpdateError) -> AuthError {
    match error {
        UpdateError::Cancelled => AuthError::Cancelled,
        UpdateError::TimedOut => AuthError::TimedOut,
        UpdateError::Integrity => AuthError::Integrity,
        UpdateError::File(error) => AuthError::File(error),
        _ => AuthError::Network,
    }
}

fn display_text(text: &str, maximum: usize) -> Option<String> {
    let text = text
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(maximum)
        .collect::<String>();
    (!text.is_empty()).then_some(text)
}

fn valid_reason(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte == b'_' || byte.is_ascii_lowercase())
}

fn valid_identifier(value: &str, maximum: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn valid_secret(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
