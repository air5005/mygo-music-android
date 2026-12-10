use eframe::egui::Color32;

use super::{CatalogKind, OnlineRequest, Provider, community};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum SourceKind {
    Music,
    Radio,
    Podcast,
    Library,
}

impl SourceKind {
    pub(super) fn of(provider: &Provider) -> Self {
        use community::Category;
        match provider.id.as_str() {
            "roamdial" | "radio" | "qingting" | "ajmide" | "cnradio" => Self::Radio,
            "ximalaya" | "xiaoyuzhou" | "missevan-music" | "lrts" | "tingbook" | "pocket-casts"
            | "overcast" | "apple-podcasts" => Self::Podcast,
            id => match community::category_for(id) {
                Some(Category::Library) => Self::Library,
                Some(Category::Music) => Self::Music,
                _ if provider.can("shows") => Self::Podcast,
                Some(Category::Radio) => Self::Radio,
                _ if provider.can("stations") && !provider.can("search") => Self::Radio,
                _ => Self::Music,
            },
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Music => "音乐",
            Self::Radio => "网络电台",
            Self::Podcast => "播客与有声节目",
            Self::Library => "私有曲库",
        }
    }

    pub(super) fn accent(self, id: &str) -> Color32 {
        let (r, g, b) = match id {
            "qqmusic" => (108, 228, 159),
            "netease" => (255, 121, 132),
            "bilibili" => (106, 203, 248),
            "kugou-lite" => (130, 174, 255),
            "migu" => (245, 148, 208),
            "mygo-queyue" => (110, 214, 195),
            "bodian" => (210, 158, 255),
            "incompetech" => (240, 203, 128),
            "roamdial" => (126, 193, 255),
            "kuwo" => (251, 215, 102),
            "qianqian" => (246, 151, 125),
            _ => match self {
                Self::Music => (195, 235, 155),
                Self::Radio => (112, 224, 240),
                Self::Podcast => (214, 179, 255),
                Self::Library => (242, 203, 141),
            },
        };
        Color32::from_rgb(r, g, b)
    }

    pub(super) fn window_colors(self, id: &str) -> (Color32, Color32) {
        let (base, panels) = match id {
            "qqmusic" => ([11, 37, 24], [18, 68, 40]),
            "netease" => ([51, 16, 24], [89, 27, 39]),
            "bilibili" => ([12, 34, 43], [20, 64, 78]),
            "kugou-lite" => ([21, 24, 54], [36, 48, 98]),
            "migu" => ([47, 20, 39], [82, 34, 69]),
            "mygo-queyue" => ([12, 34, 33], [15, 66, 62]),
            "bodian" => ([38, 20, 54], [67, 34, 99]),
            "incompetech" | "kuwo" => ([44, 29, 13], [72, 49, 23]),
            "roamdial" => ([12, 26, 58], [22, 50, 95]),
            _ => {
                let accent = self.accent(id);
                let dark = Color32::from_rgb(16, 21, 24);
                return (
                    dark.lerp_to_gamma(accent, 0.17),
                    dark.lerp_to_gamma(accent, 0.30),
                );
            }
        };
        (
            Color32::from_rgb(base[0], base[1], base[2]),
            Color32::from_rgb(panels[0], panels[1], panels[2]),
        )
    }

    pub(super) fn landing(self, provider: &Provider) -> Option<OnlineRequest> {
        if self == Self::Radio && provider.can("stations") {
            return Some(OnlineRequest::List(CatalogKind::Stations));
        }
        if self == Self::Podcast && provider.can("shows") {
            return Some(OnlineRequest::List(CatalogKind::Shows));
        }
        if provider.can("home") {
            return Some(OnlineRequest::Home);
        }
        [
            ("stations", CatalogKind::Stations),
            ("shows", CatalogKind::Shows),
            ("playlists", CatalogKind::Playlists),
            ("savedAlbums", CatalogKind::Albums),
        ]
        .into_iter()
        .find_map(|(method, kind)| provider.can(method).then_some(OnlineRequest::List(kind)))
    }
}
