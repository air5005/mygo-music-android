use serde_json::{Value, json};

use super::{Provider, RemoteTrack};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogKind {
    Tracks,
    Albums,
    Artists,
    Playlists,
    Shows,
    Stations,
    Browse,
}

impl CatalogKind {
    pub const SEARCH_KINDS: [Self; 5] = [
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Playlists,
        Self::Shows,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Tracks => "歌曲",
            Self::Albums => "专辑",
            Self::Artists => "艺人",
            Self::Playlists => "歌单",
            Self::Shows => "播客",
            Self::Stations => "电台",
            Self::Browse => "浏览",
        }
    }

    pub const fn search_key(self) -> Option<&'static str> {
        match self {
            Self::Stations | Self::Browse => None,
            _ => Some(self.key()),
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Playlists => "playlists",
            Self::Shows => "shows",
            Self::Stations => "stations",
            Self::Browse => "links",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub image_url: String,
    pub kind: CatalogKind,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub tracks: Vec<RemoteTrack>,
    pub entries: Vec<CatalogEntry>,
    pub more: bool,
    pub title: String,
}

impl Provider {
    pub fn catalog_search(
        &self,
        query: &str,
        kind: CatalogKind,
        offset: usize,
    ) -> Result<Catalog, String> {
        if self.is_jamendo() && kind == CatalogKind::Playlists {
            return super::jamendo::playlists(self, Some(query), offset);
        }
        let mut result = Catalog::with_title(format!("搜索 · {}", kind.label()));
        if kind == CatalogKind::Tracks || self.public_catalog.is_some() {
            let songs = self.search(query, offset)?;
            result.tracks = songs.tracks;
            result.more = songs.more;
            return Ok(result);
        }
        let key = kind
            .search_key()
            .ok_or_else(|| format!("{}不支持关键词搜索", kind.label()))?;
        let value = self.call("search", self.search_params(query, key, offset))?;
        result.add_object(&value)?;
        Ok(result)
    }

    pub fn catalog_home(&self) -> Result<Catalog, String> {
        if self.native_roamdial() {
            return super::roamdial::home();
        }
        let value = self.call("home", Value::Null)?;
        Catalog::browse(self.name.clone(), value)
    }

    pub fn catalog_list(&self, kind: CatalogKind, offset: usize) -> Result<Catalog, String> {
        if self.is_jamendo() && kind == CatalogKind::Playlists {
            return super::jamendo::playlists(self, None, offset);
        }
        let mut result = Catalog::with_title(kind.label().into());
        match kind {
            CatalogKind::Tracks => {
                result.add_object(&self.call("liked", json!({"offset":offset}))?)?
            }
            CatalogKind::Albums => {
                result.add_object(&self.call("savedAlbums", json!({"offset":offset}))?)?
            }
            CatalogKind::Playlists | CatalogKind::Shows | CatalogKind::Stations => {
                let value = self.call(kind.key(), Value::Null)?;
                result.add_entries(kind, &value);
            }
            CatalogKind::Browse => return self.catalog_home(),
            CatalogKind::Artists => return Err("此音源协议未提供艺人列表".into()),
        }
        Ok(result)
    }

    pub fn catalog_open(&self, entry: &CatalogEntry, offset: usize) -> Result<Catalog, String> {
        if self.is_jamendo() && entry.kind == CatalogKind::Playlists {
            return super::jamendo::playlist(self, entry);
        }
        let mut result = Catalog::with_title(entry.name.clone());
        let (method, params) = match entry.kind {
            CatalogKind::Albums => ("album", json!({"id": entry.id, "offset": offset})),
            CatalogKind::Artists => ("artist", json!({"id": entry.id})),
            CatalogKind::Playlists => ("playlist", json!({"id": entry.id, "offset": offset})),
            CatalogKind::Shows => ("show", json!({"id": entry.id, "offset": offset})),
            CatalogKind::Stations => {
                result.add_tracks(&self.call("stationNext", json!({"id": entry.id}))?)?;
                return Ok(result);
            }
            CatalogKind::Browse => {
                if self.native_roamdial() {
                    return super::roamdial::browse(&entry.id);
                }
                return Catalog::browse(
                    entry.name.clone(),
                    self.call("browse", json!({"page":entry.id}))?,
                );
            }
            CatalogKind::Tracks => return Err("歌曲没有单独的目录详情".into()),
        };
        result.add_object(&self.call(method, params)?)?;
        Ok(result)
    }
}

impl Catalog {
    fn with_title(title: String) -> Self {
        Self {
            title,
            ..Self::default()
        }
    }

    fn browse(fallback: String, value: Value) -> Result<Self, String> {
        let mut result = Self::with_title(
            value["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or(fallback),
        );
        result.add_object(&value)?;
        if let Some(sections) = value["sections"].as_array() {
            for section in sections {
                result.add_object(section)?;
                if let Some(id) = section["morePage"].as_str().filter(|id| !id.is_empty()) {
                    result.entries.push(CatalogEntry {
                        id: id.into(),
                        name: section["pageTitle"]
                            .as_str()
                            .or_else(|| section["title"].as_str())
                            .unwrap_or("查看更多")
                            .into(),
                        description: section["subtitle"].as_str().unwrap_or_default().into(),
                        image_url: String::new(),
                        kind: CatalogKind::Browse,
                    });
                }
            }
        }
        Ok(result)
    }

    fn add_object(&mut self, value: &Value) -> Result<(), String> {
        self.more |= value["more"].as_bool().unwrap_or_default();
        self.add_tracks(&value["tracks"])?;
        self.add_tracks(&value["episodes"])?;
        for kind in [
            CatalogKind::Albums,
            CatalogKind::Artists,
            CatalogKind::Playlists,
            CatalogKind::Shows,
            CatalogKind::Stations,
            CatalogKind::Browse,
        ] {
            self.add_entries(kind, &value[kind.key()]);
        }
        Ok(())
    }

    fn add_entries(&mut self, kind: CatalogKind, value: &Value) {
        let Some(items) = value.as_array() else {
            return;
        };
        for item in items {
            let id_key = if kind == CatalogKind::Browse {
                "page"
            } else {
                "id"
            };
            let Some(id) = item[id_key].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let name = item["name"]
                .as_str()
                .or_else(|| item["title"].as_str())
                .unwrap_or(id);
            let description = item["description"]
                .as_str()
                .or_else(|| item["subtitle"].as_str())
                .or_else(|| item["publisher"].as_str())
                .unwrap_or_default();
            self.entries.push(CatalogEntry {
                id: id.into(),
                name: name.into(),
                description: description.into(),
                image_url: item["imageUrl"].as_str().unwrap_or_default().into(),
                kind,
            });
        }
    }

    fn add_tracks(&mut self, value: &Value) -> Result<(), String> {
        if !value.is_null() {
            let tracks = serde_json::from_value::<Vec<RemoteTrack>>(value.clone())
                .map_err(super::display)?;
            self.tracks.extend(tracks);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_passes_keyword_only_to_fanqie() {
        let root = tempfile::tempdir().unwrap();
        for (id, expects_keyword) in [("fanqie-music", true), ("another-source", false)] {
            let dir = root.path().join(id);
            std::fs::create_dir(&dir).unwrap();
            let manifest = json!({"id": id, "name": id, "version": "1.0.0", "main": "index.js"});
            std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
            let js = format!(
                r#"export function search({{ query, keyword, kind, offset, page = 1 }}) {{
                    if (query !== "客家歌" || offset !== 0 || page !== 1 ||
                        ({expects_keyword} ? keyword !== query : keyword !== undefined)) {{
                        return {{ tracks: [] }};
                    }}
                    return {{ tracks: [{{ id: kind, name: query }}] }};
                }}"#
            );
            std::fs::write(dir.join("index.js"), js).unwrap();
            let provider = Provider::load(root.path(), &dir).unwrap();
            let tracks = provider.search("客家歌", 0).unwrap().tracks;
            assert_eq!(tracks.len(), 1, "{id}: song search");
            assert_eq!(tracks[0].id, "tracks");
            let albums = provider
                .catalog_search("客家歌", CatalogKind::Albums, 0)
                .unwrap();
            assert_eq!(albums.tracks.len(), 1, "{id}: catalog search");
            assert_eq!(albums.tracks[0].id, "albums");
        }
    }

    #[test]
    fn browse_collects_track_rows_and_typed_navigation_from_sections() {
        let page = Catalog::browse("Fallback".into(), json!({
            "title":"首页", "sections":[
                {"title":"每日歌单", "morePage":"daily", "tracks":[{"id":"t1","name":"Track","duration":1500.0}]},
                {"albums":[{"id":"a1","name":"Album","imageUrl":"https://example.com/album.png"}], "links":[{"title":"电台","page":"stations","subtitle":"On air"}]}
            ]
        })).unwrap();
        assert_eq!(page.title, "首页");
        assert_eq!(page.tracks[0].duration_ms, 1500);
        assert_eq!(page.entries[0].id, "daily");
        assert_eq!(page.entries[1].kind, CatalogKind::Albums);
        assert_eq!(page.entries[2].description, "On air");
    }
}
