use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::blocking::Client;
use serde::{Deserialize, de::DeserializeOwned};

use super::{Catalog, CatalogEntry, CatalogKind, RemoteTrack, SearchResult, Stream, host};

const ORIGIN: &str = "https://roamdial.com/api/globe?part=";
const PAGE_SIZE: usize = 60;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
static DIRECTORY: Mutex<Option<Arc<Directory>>> = Mutex::new(None);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Core {
    built_at: String,
    countries: Vec<[String; 3]>,
    genres: Vec<String>,
    genres_en: Vec<String>,
    c: Vec<usize>,
    g: Vec<usize>,
    pop: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rest {
    built_at: String,
    id: Vec<String>,
    name: Vec<String>,
    url: Vec<String>,
    tags: Vec<String>,
    state: Vec<String>,
}

struct Station {
    track: RemoteTrack,
    url: String,
    country: usize,
    genre: usize,
    priority: i64,
    keywords: String,
}

struct Directory {
    stations: Vec<Station>,
    countries: Vec<String>,
    genres: Vec<String>,
}

fn directory() -> Result<Arc<Directory>, String> {
    let mut cache = DIRECTORY.lock().map_err(|_| "无法读取 RoamDial 电台目录")?;
    if let Some(directory) = cache.as_ref() {
        return Ok(Arc::clone(directory));
    }
    let client = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(22))
        .build()
        .map_err(|_| "无法初始化 RoamDial 网络连接")?;
    let (core, rest) = std::thread::scope(|scope| {
        let core = scope.spawn(|| download(&client, "core"));
        let rest = download(&client, "rest");
        Ok::<_, String>((core.join().map_err(|_| "RoamDial 目录读取中断")??, rest?))
    })?;
    let directory = Arc::new(Directory::merge(core, rest)?);
    *cache = Some(Arc::clone(&directory));
    Ok(directory)
}

fn download<T: DeserializeOwned>(client: &Client, part: &str) -> Result<T, String> {
    let response = client
        .get(format!("{ORIGIN}{part}"))
        .send()
        .map_err(|error| {
            if error.is_timeout() {
                "RoamDial 目录请求超时"
            } else {
                "无法连接 RoamDial 目录服务"
            }
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "RoamDial 目录服务返回 HTTP {}",
            response.status().as_u16()
        ));
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "RoamDial 目录下载中断或超时")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("RoamDial 目录超出大小限制".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "RoamDial 目录格式无法读取".into())
}

impl Directory {
    fn merge(core: Core, rest: Rest) -> Result<Self, String> {
        let count = rest.id.len();
        if core.built_at != rest.built_at
            || [
                core.c.len(),
                core.g.len(),
                core.pop.len(),
                rest.name.len(),
                rest.url.len(),
                rest.tags.len(),
                rest.state.len(),
            ]
            .into_iter()
            .any(|length| length != count)
        {
            return Err("RoamDial 正在更新目录，请重试".into());
        }
        let mut stations = Vec::with_capacity(count);
        let rows = rest
            .id
            .into_iter()
            .zip(rest.name)
            .zip(rest.url)
            .zip(rest.tags)
            .zip(rest.state);
        for (i, ((((id, name), url), tags), state)) in rows.enumerate() {
            let Ok(stream_url) = host::http_url(&url) else {
                continue;
            };
            let path = stream_url.path().to_ascii_lowercase();
            if id.is_empty()
                || [".m3u8", ".m3u", ".pls", ".xspf"]
                    .iter()
                    .any(|suffix| path.ends_with(suffix))
            {
                continue;
            }
            let country = core.c[i];
            let genre = core.g[i];
            let country_names = core.countries.get(country);
            let country_label = country_names.map(|row| row[1].as_str()).unwrap_or_default();
            let genre_label = core
                .genres
                .get(genre)
                .map(String::as_str)
                .unwrap_or_default();
            let title = if name.trim().is_empty() {
                "未命名电台"
            } else {
                name.trim()
            };
            let keywords = [
                title,
                &tags,
                &state,
                country_label,
                country_names.map(|row| row[2].as_str()).unwrap_or_default(),
                genre_label,
                core.genres_en
                    .get(genre)
                    .map(String::as_str)
                    .unwrap_or_default(),
            ]
            .join(" ")
            .to_lowercase();
            stations.push(Station {
                track: RemoteTrack {
                    id,
                    title: title.into(),
                    artist: country_label.into(),
                    album: genre_label.into(),
                    ..RemoteTrack::default()
                },
                url,
                country,
                genre,
                priority: core.pop[i],
                keywords,
            });
        }
        if stations.is_empty() {
            return Err("RoamDial 目录没有可用的电台".into());
        }
        stations.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.track.title.cmp(&b.track.title))
        });
        Ok(Self {
            stations,
            countries: core
                .countries
                .into_iter()
                .map(|row| row[1].clone())
                .collect(),
            genres: core.genres,
        })
    }

    fn group_entries(&self, by_country: bool) -> Vec<CatalogEntry> {
        let (names, prefix) = if by_country {
            (&self.countries, "country")
        } else {
            (&self.genres, "genre")
        };
        let mut counts = vec![0; names.len()];
        for station in &self.stations {
            if let Some(count) = counts.get_mut(if by_country {
                station.country
            } else {
                station.genre
            }) {
                *count += 1;
            }
        }
        let mut groups: Vec<_> = counts
            .into_iter()
            .enumerate()
            .filter(|&(_, count)| count != 0)
            .collect();
        if by_country {
            groups.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
        }
        groups
            .into_iter()
            .map(|(i, count)| {
                link(
                    format!("{prefix}:{i}"),
                    &names[i],
                    format!("{count} 个电台"),
                )
            })
            .collect()
    }
}

fn link(id: String, name: &str, description: String) -> CatalogEntry {
    CatalogEntry {
        id,
        name: name.into(),
        description,
        image_url: String::new(),
        kind: CatalogKind::Browse,
    }
}

pub(super) fn home() -> Result<Catalog, String> {
    let data = directory()?;
    let mut entries = vec![
        link("genres".into(), "电台分类", String::new()),
        link("countries".into(), "国家与地区", String::new()),
        link("random".into(), "随便听听", String::new()),
    ];
    entries.extend(data.group_entries(false));
    entries.extend(data.group_entries(true).into_iter().take(12));
    Ok(Catalog {
        title: "全球电台".into(),
        tracks: data
            .stations
            .iter()
            .take(24)
            .map(|s| s.track.clone())
            .collect(),
        entries,
        ..Catalog::default()
    })
}

pub(super) fn browse(page: &str) -> Result<Catalog, String> {
    let data = directory()?;
    match page {
        "genres" | "countries" => Ok(Catalog {
            title: if page == "genres" {
                "电台分类"
            } else {
                "国家与地区"
            }
            .into(),
            entries: data.group_entries(page == "countries"),
            ..Catalog::default()
        }),
        "random" => {
            let day = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                / 86400;
            let mut stations: Vec<_> = data.stations.iter().collect();
            fastrand::Rng::with_seed(day).shuffle(&mut stations);
            Ok(Catalog {
                title: "随便听听".into(),
                tracks: stations
                    .into_iter()
                    .take(PAGE_SIZE)
                    .map(|s| s.track.clone())
                    .collect(),
                ..Catalog::default()
            })
        }
        _ => {
            let (group, index) = page.split_once(':').ok_or("这个电台分类已不存在")?;
            let index: usize = index.parse().map_err(|_| "这个电台分类已不存在")?;
            let names = match group {
                "country" => &data.countries,
                "genre" => &data.genres,
                _ => return Err("这个电台分类已不存在".into()),
            };
            Ok(Catalog {
                title: names.get(index).ok_or("这个电台分类已不存在")?.clone(),
                tracks: data
                    .stations
                    .iter()
                    .filter(|station| {
                        if group == "country" {
                            station.country == index
                        } else {
                            station.genre == index
                        }
                    })
                    .take(PAGE_SIZE)
                    .map(|s| s.track.clone())
                    .collect(),
                ..Catalog::default()
            })
        }
    }
}

pub(super) fn search(query: &str, offset: usize) -> Result<SearchResult, String> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Ok(SearchResult::default());
    }
    let data = directory()?;
    let words: Vec<_> = query.split_whitespace().collect();
    let mut matches: Vec<_> = data
        .stations
        .iter()
        .filter_map(|station| {
            if !words.iter().all(|word| station.keywords.contains(word)) {
                return None;
            }
            let name = station.track.title.to_lowercase();
            let rank = if name.starts_with(&query) {
                0
            } else if name.contains(&query) {
                1
            } else {
                2
            };
            Some((rank, station))
        })
        .collect();
    matches.sort_by_key(|&(rank, _)| rank);
    let more = matches.len() > offset.saturating_add(PAGE_SIZE);
    let tracks = matches
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE)
        .map(|(_, s)| s.track.clone())
        .collect();
    Ok(SearchResult { tracks, more })
}

pub(super) fn stream(id: &str) -> Result<Stream, String> {
    let data = directory()?;
    let station = data
        .stations
        .iter()
        .find(|station| station.track.id == id)
        .ok_or("这个电台已不在目录里")?;
    let path = host::http_url(&station.url)?.path().to_ascii_lowercase();
    let format = match path.rsplit_once('.').map(|(_, extension)| extension) {
        Some("aac") => "aac",
        Some("ogg" | "opus") => "ogg",
        Some("m4a") => "m4a",
        Some("flac") => "flac",
        Some("wav") => "wav",
        _ => "mp3",
    };
    Ok(Stream {
        url: station.url.clone(),
        format: format.into(),
        ..Stream::default()
    })
}
