use std::{io::Read, path::Path, time::Duration};

use reqwest::{Url, blocking::Client};
use serde_json::Value;

use super::{Provider, RemoteTrack, SearchResult, Stream, display, jamendo};

const PAGE_SIZE: usize = 24;
const USER_AGENT: &str = concat!(
    "imusic/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/air5005/mygo-music-android)"
);

#[derive(Clone, Copy)]
pub(super) enum PublicCatalog {
    Podcasts,
    Wikimedia,
    Audius,
    Jamendo,
}

pub(super) fn providers(root: &Path) -> Vec<Provider> {
    [
        (PublicCatalog::Podcasts, "itunes-podcasts", "Apple 播客"),
        (
            PublicCatalog::Wikimedia,
            "wikimedia-commons",
            "维基共享资源",
        ),
        (PublicCatalog::Audius, "audius", "Audius"),
        (PublicCatalog::Jamendo, "jamendo", "Jamendo"),
    ]
    .into_iter()
    .map(|(catalog, id, name)| Provider {
        id: id.into(),
        name: name.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        settings: if matches!(catalog, PublicCatalog::Jamendo) {
            vec![jamendo::setting()]
        } else {
            Vec::new()
        },
        dir: root.to_owned(),
        entry: Default::default(),
        data_dir: root.join(".data").join(id),
        permissions: Vec::new(),
        request_headers: Vec::new(),
        translations: Default::default(),
        platform: Default::default(),
        exports: if matches!(catalog, PublicCatalog::Jamendo) {
            [
                "search".into(),
                "stream".into(),
                "playlists".into(),
                "playlist".into(),
            ]
            .into()
        } else {
            ["search".into(), "stream".into()].into()
        },
        session: Default::default(),
        public_catalog: Some(catalog),
        jamendo_installation: None,
    })
    .collect()
}

impl PublicCatalog {
    pub(super) fn search(
        self,
        provider: &Provider,
        query: &str,
        offset: usize,
    ) -> Result<SearchResult, String> {
        let query = query.trim();
        if query.is_empty() || matches!(self, Self::Podcasts) && offset > 0 {
            return Ok(SearchResult::default());
        }
        if matches!(self, Self::Jamendo) {
            return jamendo::search(provider, query, offset);
        }
        let client = client()?;
        let limit = PAGE_SIZE.to_string();
        match self {
            Self::Podcasts => {
                let response = client
                    .get("https://itunes.apple.com/search")
                    .query(&[
                        ("media", "podcast"),
                        ("entity", "podcastEpisode"),
                        ("term", query),
                        ("limit", limit.as_str()),
                        ("country", "US"),
                    ])
                    .send();
                let data = read_response(response)?;
                let tracks = data
                    .get("results")
                    .and_then(Value::as_array)
                    .ok_or("Apple 播客返回了无法识别的结果")?
                    .iter()
                    .filter_map(podcast_track)
                    .collect();
                Ok(SearchResult {
                    tracks,
                    more: false,
                })
            }
            Self::Wikimedia => {
                let query = format!("{query} filetype:audio");
                let offset = offset.to_string();
                let response = client
                    .get("https://commons.wikimedia.org/w/api.php")
                    .query(&[
                        ("action", "query"),
                        ("format", "json"),
                        ("formatversion", "2"),
                        ("generator", "search"),
                        ("gsrnamespace", "6"),
                        ("gsrsearch", &query),
                        ("gsrlimit", &limit),
                        ("gsroffset", &offset),
                        ("prop", "imageinfo"),
                        ("iiprop", "url|mime|extmetadata"),
                    ])
                    .send();
                let data = read_response(response)?;
                if data.get("error").is_some() {
                    return Err("维基共享资源无法处理这次搜索".into());
                }
                let mut pages: Vec<_> = data["query"]["pages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .collect();
                pages.sort_by_key(|page| page["index"].as_u64().unwrap_or(u64::MAX));
                let tracks = pages.into_iter().filter_map(wikimedia_track).collect();
                Ok(SearchResult {
                    tracks,
                    more: false,
                })
            }
            Self::Audius => {
                let offset = offset.to_string();
                let data = read_response(
                    client
                        .get("https://api.audius.co/v1/tracks/search")
                        .query(&[
                            ("query", query),
                            ("limit", limit.as_str()),
                            ("offset", offset.as_str()),
                            ("app_name", "imusic"),
                        ])
                        .send(),
                )?;
                let entries = data["data"]
                    .as_array()
                    .ok_or("Audius 返回了无法识别的结果")?;
                let tracks = entries.iter().filter_map(audius_track).collect();
                Ok(SearchResult {
                    tracks,
                    more: entries.len() == PAGE_SIZE,
                })
            }
            Self::Jamendo => unreachable!("Jamendo uses its authenticated catalogue"),
        }
    }

    pub(super) fn stream(self, provider: &Provider, id: &str) -> Result<Stream, String> {
        if matches!(self, Self::Jamendo) {
            return jamendo::stream(provider, id);
        }
        if matches!(self, Self::Audius) {
            if !audius_id(id) {
                return Err("Audius 曲目编号无效".into());
            }
            return Ok(Stream {
                url: format!("https://api.audius.co/v1/tracks/{id}/stream?app_name=imusic"),
                format: "mp3".into(),
                ..Stream::default()
            });
        }
        let url = public_url(id).ok_or("此音频没有可用的公开网址")?;
        if matches!(self, Self::Wikimedia) && url.host_str() != Some("upload.wikimedia.org") {
            return Err("维基共享资源音频地址无效".into());
        }
        let format = audio_format(&url).unwrap_or("mp3");
        let mut stream = Stream {
            url: url.into(),
            format: format.into(),
            ..Stream::default()
        };
        if matches!(self, Self::Wikimedia) {
            stream
                .headers
                .insert("User-Agent".into(), USER_AGENT.into());
        }
        Ok(stream)
    }
}

pub(super) fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent(USER_AGENT)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(display)
}

fn audius_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn audius_track(data: &Value) -> Option<RemoteTrack> {
    let id = data["id"].as_str().filter(|id| audius_id(id))?;
    Some(RemoteTrack {
        id: id.into(),
        title: data["title"].as_str()?.into(),
        artist: data["user"]["name"].as_str().unwrap_or_default().into(),
        duration_ms: data["duration"]
            .as_u64()
            .unwrap_or_default()
            .saturating_mul(1000),
        unavailable: data["access"]["stream"].as_bool() != Some(true)
            || data["is_available"].as_bool() == Some(false)
            || data["is_stream_gated"].as_bool() == Some(true),
        ..RemoteTrack::default()
    })
}

pub(super) fn read_response(
    response: Result<reqwest::blocking::Response, reqwest::Error>,
) -> Result<Value, String> {
    let response = response.map_err(|error| {
        if error.is_timeout() {
            "音源查询超时"
        } else {
            "无法连接公开音源"
        }
    })?;
    if !response.status().is_success() {
        return Err(format!("音源返回 HTTP {}", response.status().as_u16()));
    }
    let mut body = Vec::new();
    response
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut body)
        .map_err(|_| "无法读取音源返回的目录")?;
    if body.len() > 4 * 1024 * 1024 {
        return Err("音源目录返回过大".into());
    }
    serde_json::from_slice(&body).map_err(|_| "无法解析音源目录".into())
}

fn public_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let domain = url.domain()?.trim_end_matches('.');
    (url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && domain.contains('.')
        && ![".local", ".localhost", ".internal", ".home.arpa"]
            .iter()
            .any(|suffix| domain.ends_with(suffix)))
    .then_some(url)
}

fn audio_format(url: &Url) -> Option<&'static str> {
    match url.path().rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "ogg" | "oga" | "opus" => Some("ogg"),
        "mp3" => Some("mp3"),
        "m4a" => Some("m4a"),
        "aac" => Some("aac"),
        "flac" => Some("flac"),
        "wav" => Some("wav"),
        _ => None,
    }
}

fn podcast_track(data: &Value) -> Option<RemoteTrack> {
    if data["kind"].as_str()? != "podcast-episode" {
        return None;
    }
    let audio = public_url(data["episodeUrl"].as_str()?)?;
    Some(RemoteTrack {
        id: audio.into(),
        title: data["trackName"].as_str()?.into(),
        artist: data["artistName"].as_str().unwrap_or_default().into(),
        album: data["collectionName"].as_str().unwrap_or_default().into(),
        duration_ms: data["trackTimeMillis"].as_u64().unwrap_or_default(),
        ..RemoteTrack::default()
    })
}

fn wikimedia_track(page: &Value) -> Option<RemoteTrack> {
    let info = page["imageinfo"].as_array()?.first()?;
    let audio = public_url(info["url"].as_str()?)?;
    if audio.host_str()? != "upload.wikimedia.org" {
        return None;
    }
    let extension = audio_format(&audio)?;
    let mime = info["mime"].as_str()?;
    if !mime.starts_with("audio/") && !(mime == "application/ogg" && extension == "ogg") {
        return None;
    }
    let license = info["extmetadata"]["LicenseShortName"]["value"].as_str()?;
    if !matches!(license, "Public domain" | "PDM" | "CC0" | "CC0 1.0") {
        return None;
    }
    let title = page["title"].as_str()?.strip_prefix("File:")?;
    let title = title.rsplit_once('.').map_or(title, |(title, _)| title);
    Some(RemoteTrack {
        id: audio.into(),
        title: title.into(),
        artist: "维基共享资源".into(),
        album: license.into(),
        ..RemoteTrack::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn audius_exposes_only_public_streams_as_playable() {
        let mut track = json!({
            "id": "D7KyD", "title": "Fixture", "access": { "stream": true },
            "is_available": true, "is_stream_gated": false
        });
        assert!(!audius_track(&track).unwrap().unavailable);
        track["is_stream_gated"] = Value::Bool(true);
        assert!(audius_track(&track).unwrap().unavailable);
        let root = tempfile::tempdir().unwrap();
        let audius = providers(root.path())
            .into_iter()
            .find(|provider| provider.id == "audius")
            .unwrap();
        assert!(audius.stream("../foo", "high").is_err());
    }

    #[test]
    #[ignore = "requires live public audio services"]
    fn smoke_public_search_and_audio() {
        let root = tempfile::tempdir().unwrap();
        for (provider, query) in
            providers(root.path())
                .into_iter()
                .zip(["history", "Beethoven", "jazz"])
        {
            let result = provider
                .search(query, 0)
                .unwrap_or_else(|error| panic!("{} search: {error}", provider.id));
            assert!(
                !result.tracks.is_empty(),
                "{} returned no results",
                provider.id
            );
            let started = result
                .tracks
                .iter()
                .filter(|track| !track.unavailable)
                .take(3)
                .any(|track| {
                    let attempt = || -> Result<(), String> {
                        let mut stream = provider.stream(&track.id, "high")?;
                        stream.headers.insert("Range".into(), "bytes=0-127".into());
                        let mut response = stream.open()?;
                        let content_type = response
                            .headers()
                            .get("content-type")
                            .and_then(|value| value.to_str().ok())
                            .unwrap_or_default();
                        if !content_type.starts_with("audio/")
                            && !content_type.starts_with("application/ogg")
                            && !content_type.starts_with("application/octet-stream")
                        {
                            return Err(format!("unexpected content type: {content_type}"));
                        }
                        response.read_exact(&mut [0; 32]).map_err(display)
                    };
                    match attempt() {
                        Ok(()) => {
                            eprintln!("{} returned audio for {}", provider.id, track.title);
                            true
                        }
                        Err(error) => {
                            eprintln!("{} audio: {error}", provider.id);
                            false
                        }
                    }
                });
            assert!(started, "{} did not return any audio", provider.id);
        }
    }
}
