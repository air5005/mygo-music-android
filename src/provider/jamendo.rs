use std::{fs, io::ErrorKind};

use reqwest::{Url, blocking::Client};
use serde_json::{Value, json};

use crate::authorization::{AuthError, AuthorizationClient};

use super::{
    Catalog, CatalogEntry, CatalogKind, Provider, RemoteTrack, SearchResult, Setting, Stream,
    display, public_catalogs,
};

pub(super) const CLIENT_ID: &str = "jamendo.client_id";
const API: &str = "https://api.jamendo.com/v3.0";
const PAGE_SIZE: usize = 30;
const AUDIO_PARAMS: [(&str, &str); 2] =
    [("track_type", "single albumtrack"), ("audioformat", "mp32")];

pub(super) fn setting() -> Setting {
    Setting {
        key: CLIENT_ID.into(),
        label: "Jamendo Client ID".into(),
        help: "填写在 Jamendo 开发者平台登记的只读应用 Client ID。保存后即可搜索公开音乐与歌单。"
            .into(),
        link: "https://devportal.jamendo.com/".into(),
        kind: "password".into(),
        ..Setting::default()
    }
}

pub(super) fn set_client_id(provider: &Provider, value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return match fs::remove_file(provider.encrypted_path()) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(display(error)),
        };
    }
    if !(8..=128).contains(&value.len())
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err("Jamendo Client ID 格式无效，请从开发者平台复制。".into());
    }
    Api::new(value)?.get("tracks", &[("limit", "1")])?;
    provider.write_account_storage(&[(CLIENT_ID.into(), json!(value))].into())
}

struct Api {
    client: Client,
    client_id: String,
}

impl Api {
    fn new(client_id: &str) -> Result<Self, String> {
        Ok(Self {
            client: public_catalogs::client()?,
            client_id: client_id.into(),
        })
    }

    fn for_provider(provider: &Provider) -> Result<Self, String> {
        let storage = provider.read_storage(true)?;
        let id = storage
            .get(CLIENT_ID)
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or("请先在 Jamendo 音源设置中填写开发者 Client ID。")?;
        Self::new(id)
    }

    fn get(&self, method: &str, parameters: &[(&str, &str)]) -> Result<Vec<Value>, String> {
        let response = self
            .client
            .get(format!("{API}/{method}/"))
            .query(&[("client_id", self.client_id.as_str()), ("format", "json")])
            .query(parameters)
            .send();
        read_results(public_catalogs::read_response(response)?)
    }
}

fn lookup(
    provider: &Provider,
    operation: Value,
    method: &str,
    parameters: &[(&str, &str)],
) -> Result<Vec<Value>, String> {
    if provider.encrypted_path().is_file() || provider.jamendo_installation.is_none() {
        return Api::for_provider(provider)?.get(method, parameters);
    }
    let installation = provider
        .jamendo_installation
        .as_ref()
        .ok_or("当前设备需要先完成授权。")?;
    let result = AuthorizationClient::new()
        .and_then(|client| client.query_jamendo(installation, operation))
        .map_err(|error| match &error {
            AuthError::Rejected { reason, .. } if reason == "jamendo_unavailable" => {
                "授权服务器上的 Jamendo 尚未配置。你也可以使用个人 Client ID。".into()
            }
            AuthError::Rejected { reason, .. } if reason == "jamendo_upstream_error" => {
                "授权服务器暂时无法访问 Jamendo 曲库。".into()
            }
            _ => error.to_string(),
        })?;
    read_results(result)
}

fn read_results(mut data: Value) -> Result<Vec<Value>, String> {
    let headers = &data["headers"];
    if headers["status"] == "failed" || headers["code"].as_u64() != Some(0) {
        let code = headers["code"]
            .as_u64()
            .ok_or("Jamendo 返回了无法识别的结果。")?;
        let message = match code {
            5 | 11 => "Jamendo 拒绝了这个 Client ID，请核对开发者平台上的应用状态。",
            6 => "Jamendo 暂时限制了请求次数，请稍后再试。",
            _ => return Err(format!("Jamendo 暂时无法完成请求（代码 {code}）。")),
        };
        return Err(message.into());
    }
    match data["results"].take() {
        Value::Array(rows) => Ok(rows),
        _ => Err("Jamendo 返回了无法识别的曲库。".into()),
    }
}

pub(super) fn search(
    provider: &Provider,
    query: &str,
    offset: usize,
) -> Result<SearchResult, String> {
    let limit = PAGE_SIZE.to_string();
    let offset_text = offset.to_string();
    let rows = lookup(
        provider,
        json!({"operation":"tracks","query":query,"offset":offset}),
        "tracks",
        &[
            ("search", query),
            ("order", "relevance"),
            ("limit", &limit),
            ("offset", &offset_text),
            AUDIO_PARAMS[0],
            AUDIO_PARAMS[1],
        ],
    )?;
    Ok(SearchResult {
        more: rows.len() == PAGE_SIZE,
        tracks: rows.iter().filter_map(track).collect(),
    })
}

pub(super) fn playlists(
    provider: &Provider,
    query: Option<&str>,
    offset: usize,
) -> Result<Catalog, String> {
    let limit = PAGE_SIZE.to_string();
    let offset_text = offset.to_string();
    let mut parameters = vec![
        ("order", "creationdate_desc"),
        ("limit", &limit),
        ("offset", &offset_text),
    ];
    if let Some(query) = query {
        parameters.push(("namesearch", query));
    }
    let rows = lookup(
        provider,
        json!({"operation":"playlists","query":query,"offset":offset}),
        "playlists",
        &parameters,
    )?;
    Ok(Catalog {
        title: if query.is_some() {
            "搜索 · 歌单"
        } else {
            "Jamendo 公开歌单"
        }
        .into(),
        more: rows.len() == PAGE_SIZE,
        entries: rows.iter().filter_map(playlist_entry).collect(),
        ..Catalog::default()
    })
}

pub(super) fn playlist(provider: &Provider, entry: &CatalogEntry) -> Result<Catalog, String> {
    if !valid_id(&entry.id) {
        return Err("Jamendo 歌单编号无效。".into());
    }
    // The limit applies to the number of playlists, and the one selected row contains its tracks.
    let rows = lookup(
        provider,
        json!({"operation":"playlist","id":entry.id}),
        "playlists/tracks",
        &[
            ("id", &entry.id),
            ("limit", "1"),
            ("order", "track_position_asc"),
            AUDIO_PARAMS[0],
            AUDIO_PARAMS[1],
        ],
    )?;
    playlist_catalog(&rows, entry)
}

fn playlist_catalog(rows: &[Value], entry: &CatalogEntry) -> Result<Catalog, String> {
    let list = rows
        .iter()
        .find(|row| entity_id(&row["id"]).as_deref() == Some(&entry.id))
        .ok_or("Jamendo 歌单已下架或不再公开。")?;
    let tracks = list["tracks"]
        .as_array()
        .ok_or("Jamendo 未返回歌单曲目。")?;
    let mut tracks: Vec<_> = tracks
        .iter()
        .filter_map(|row| Some((number(&row["position"]), track(row)?)))
        .collect();
    tracks.sort_by_key(|(position, _)| position.unwrap_or(u64::MAX));
    Ok(Catalog {
        title: list["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(&entry.name)
            .into(),
        tracks: tracks.into_iter().map(|(_, track)| track).collect(),
        ..Catalog::default()
    })
}

pub(super) fn stream(provider: &Provider, id: &str) -> Result<Stream, String> {
    if !valid_id(id) {
        return Err("Jamendo 曲目编号无效。".into());
    }
    let rows = lookup(
        provider,
        json!({"operation":"track","id":id}),
        "tracks",
        &[("id", id), ("limit", "1"), AUDIO_PARAMS[0], AUDIO_PARAMS[1]],
    )?;
    resolve_stream(&rows, id)
}

fn resolve_stream(rows: &[Value], id: &str) -> Result<Stream, String> {
    let url = rows
        .iter()
        .find(|row| entity_id(&row["id"]).as_deref() == Some(id))
        .and_then(|row| media_url(&row["audio"]))
        .ok_or("unavailable: 这首 Jamendo 曲目已不可在线播放。")?;
    Ok(Stream {
        url,
        format: "mp3".into(),
        ..Stream::default()
    })
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit())
}

fn entity_id(value: &Value) -> Option<String> {
    if let Some(id) = value.as_str() {
        return valid_id(id).then(|| id.to_owned());
    }
    Some(value.as_u64()?.to_string())
}

fn media_url(value: &Value) -> Option<String> {
    let url = Url::parse(value.as_str()?).ok()?;
    let host = url.host_str()?;
    (url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && (host == "jamendo.com" || host.ends_with(".jamendo.com")))
    .then(|| url.into())
}

fn track(row: &Value) -> Option<RemoteTrack> {
    Some(RemoteTrack {
        id: entity_id(&row["id"])?,
        title: row["name"].as_str()?.into(),
        artist: row["artist_name"].as_str().unwrap_or_default().into(),
        album: row["album_name"].as_str().unwrap_or_default().into(),
        duration_ms: number(&row["duration"])
            .unwrap_or_default()
            .saturating_mul(1000),
        image_url: media_url(&row["image"])
            .or_else(|| media_url(&row["album_image"]))
            .unwrap_or_default(),
        unavailable: media_url(&row["audio"]).is_none(),
    })
}

fn playlist_entry(row: &Value) -> Option<CatalogEntry> {
    Some(CatalogEntry {
        id: entity_id(&row["id"])?,
        name: row["name"].as_str()?.into(),
        description: row["user_name"].as_str().unwrap_or_default().into(),
        image_url: media_url(&row["image"]).unwrap_or_default(),
        kind: CatalogKind::Playlists,
    })
}

pub(super) fn page_url(kind: CatalogKind, id: &str) -> Option<String> {
    if !valid_id(id) {
        return None;
    }
    match kind {
        CatalogKind::Tracks => Some(format!("https://www.jamendo.com/track/{id}")),
        CatalogKind::Playlists => Some(format!("https://www.jamendo.com/list/p{id}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_AUDIO: &str =
        "https://prod-1.storage.jamendo.com/?trackid=235&format=mp31&from=app-devsite";

    #[test]
    fn playlist_uses_public_streams_and_preserves_positions_and_repeated_tracks() {
        let list = json!({
            "id": "11696", "name": "Instrumental", "tracks": [
                {"id": 9, "name": "Hidden", "position": 2, "audio": "",
                 "audiodownload": "https://storage.jamendo.com/download/9"},
                {"id": "235", "name": "Track", "artist_name": "Artist", "duration": "216",
                 "position": "1", "audio": SAMPLE_AUDIO, "audiodownload_allowed": false},
                {"id": "235", "name": "Track", "position": 3, "audio": SAMPLE_AUDIO}
            ]
        });
        let entry = playlist_entry(&list).unwrap();
        let playlist = playlist_catalog(std::slice::from_ref(&list), &entry).unwrap();
        assert_eq!(playlist.title, "Instrumental");
        assert!(
            playlist
                .tracks
                .iter()
                .map(|track| track.id.as_str())
                .eq(["235", "9", "235"])
        );
        assert_eq!(playlist.tracks[0].duration_ms, 216_000);
        assert_eq!(playlist.tracks[0].artist, "Artist");
        assert!(!playlist.tracks[0].unavailable);
        assert!(playlist.tracks[1].unavailable);
        assert!(resolve_stream(list["tracks"].as_array().unwrap(), "9").is_err());
        assert_eq!(
            resolve_stream(list["tracks"].as_array().unwrap(), "235")
                .unwrap()
                .url,
            SAMPLE_AUDIO
        );
        assert_eq!(
            page_url(CatalogKind::Playlists, "11696").as_deref(),
            Some("https://www.jamendo.com/list/p11696")
        );
        assert!(media_url(&json!("https://jamendo.com.example.org/song.mp3")).is_none());
    }

    #[test]
    fn rejects_provider_errors_without_echoing_credentials() {
        let response = json!({
            "headers": { "status": "failed", "code": 11, "error_message": "fixture-private-value" },
            "results": [],
        });
        let message = read_results(response).unwrap_err();
        assert!(message.contains("Client ID"));
        assert!(!message.contains("fixture-private-value"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn saved_client_id_is_encrypted_and_stays_out_of_general_settings() {
        let root = tempfile::tempdir().unwrap();
        let provider = Provider::builtin_public(root.path())
            .into_iter()
            .find(Provider::is_jamendo)
            .unwrap();
        let secret = "fixture-private-value";
        assert!(provider.needs_configuration());
        provider
            .write_account_storage(&[(CLIENT_ID.into(), json!(secret))].into())
            .unwrap();
        assert!(!provider.needs_configuration());
        assert!(provider.get_setting(CLIENT_ID).as_deref() == Some(secret));
        let ciphertext = fs::read(provider.encrypted_path()).unwrap();
        assert!(
            !ciphertext
                .windows(secret.len())
                .any(|bytes| bytes == secret.as_bytes())
        );
        assert!(!provider.data_dir.join("settings.json").exists());
        provider.set_setting(CLIENT_ID, "").unwrap();
        assert!(provider.needs_configuration());
    }
}
