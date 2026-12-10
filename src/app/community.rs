use std::sync::LazyLock;

use eframe::egui::{self, Ui};
use serde::Deserialize;

use crate::provider::{CommunityPackage, Provider};

use super::{Event, MusicApp, Page};

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Category {
    #[default]
    Music,
    Radio,
    Library,
}

#[derive(Deserialize)]
struct CommunitySource {
    name: String,
    #[serde(default)]
    category: Category,
    repository: String,
    alternate_repository: Option<String>,
    note: String,
    package: Option<CommunityPackage>,
}

static CATALOG: LazyLock<Result<Vec<CommunitySource>, serde_json::Error>> = LazyLock::new(|| {
    let mut sources =
        serde_json::from_str::<Vec<_>>(include_str!("../provider/community_music.json"))?;
    sources.extend(serde_json::from_str::<Vec<_>>(include_str!(
        "../provider/community_media.json"
    ))?);
    Ok(sources)
});

#[derive(Deserialize)]
struct MusicdlSource {
    client: String,
    name: String,
    group: String,
    adapter: Option<String>,
    community: Option<String>,
}

static MUSICDL: LazyLock<Result<Vec<MusicdlSource>, serde_json::Error>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../provider/musicdl_catalog.json")));

pub(super) fn category_for(id: &str) -> Option<Category> {
    CATALOG.as_ref().ok()?.iter().find_map(|source| {
        source.package.as_ref().filter(|pkg| pkg.id == id)?;
        Some(source.category)
    })
}

#[derive(Default)]
pub(super) struct CommunityPanel {
    category: Option<Category>,
    query: String,
    installing: Option<String>,
    from_federated: bool,
    show_musicdl: bool,
}

impl MusicApp {
    pub(super) fn open_source_library(&mut self) {
        self.community.from_federated = self.page == Page::Federated;
        self.page = Page::Sources;
    }

    pub(super) fn community_view(&mut self, ui: &mut Ui) {
        if self.community.from_federated {
            if ui.button("返回多音源联搜").clicked() {
                self.page = Page::Federated;
            }
        } else if ui.button("返回在线音乐").clicked() {
            self.page = Page::Online;
        }
        ui.heading("音源库");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.community.show_musicdl, false, "imusic 音源");
            ui.selectable_value(&mut self.community.show_musicdl, true, "MusicDL 清单");
        });
        if self.community.show_musicdl {
            self.musicdl_view(ui);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut self.community.category, None, "全部");
            ui.radio_value(&mut self.community.category, Some(Category::Music), "音乐");
            ui.radio_value(
                &mut self.community.category,
                Some(Category::Radio),
                "电台与播客",
            );
            ui.radio_value(
                &mut self.community.category,
                Some(Category::Library),
                "私有曲库",
            );
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.community.query)
                .hint_text("搜索音源或仓库")
                .desired_width(250.0),
        );

        let Ok(sources) = &*CATALOG else {
            ui.colored_label(ui.visuals().error_fg_color, "无法读取内置音源清单。");
            return;
        };
        let query = self.community.query.trim().to_lowercase();
        let category = self.community.category;
        egui::ScrollArea::vertical()
            .id_salt("community-sources")
            .show(ui, |ui| {
                let mut any = false;
                for source in sources.iter().filter(|source| {
                    category.is_none_or(|selected| selected == source.category)
                        && (source.name.to_lowercase().contains(&query)
                            || source.repository.to_ascii_lowercase().contains(&query)
                            || source
                                .alternate_repository
                                .as_ref()
                                .is_some_and(|repository| {
                                    repository.to_ascii_lowercase().contains(&query)
                                }))
                }) {
                    any = true;
                    ui.separator();
                    ui.strong(&source.name);
                    ui.label(&source.note);
                    if let Some(package) = &source.package {
                        ui.horizontal_wrapped(|ui| {
                            if let Some(index) =
                                self.providers.iter().position(|p| p.id == package.id)
                            {
                                ui.label("已安装");
                                if ui.button("使用此音源").clicked() {
                                    self.select_source(index, ui.ctx());
                                    self.page = Page::Online;
                                }
                            } else if self.community.installing.as_deref()
                                == Some(package.id.as_str())
                            {
                                ui.spinner();
                                ui.label("正在安装…");
                            } else if package.supports_current_platform() {
                                if ui
                                    .add_enabled(!self.waiting_providers, egui::Button::new("安装"))
                                    .clicked()
                                {
                                    self.install_community_source(ui.ctx(), source);
                                }
                            } else {
                                ui.label("当前平台暂不可安装");
                            }
                            let platforms = package
                                .platforms
                                .iter()
                                .map(|platform| match platform.as_str() {
                                    "windows" => "Windows",
                                    "android" => "Android",
                                    other => other,
                                })
                                .collect::<Vec<_>>()
                                .join(" / ");
                            ui.label(format!("{} · {}", platforms, package.version));
                            ui.hyperlink_to("插件仓库", &source.repository);
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("暂不可在应用内安装");
                            ui.hyperlink_to("插件仓库", &source.repository);
                            if let Some(repository) = &source.alternate_repository {
                                ui.hyperlink_to("替代插件仓库", repository);
                            }
                        });
                    }
                }
                if !any {
                    ui.label("未找到匹配的音源。");
                }
            });
    }

    fn musicdl_view(&mut self, ui: &mut Ui) {
        let Ok(sources) = &*MUSICDL else {
            ui.colored_label(ui.visuals().error_fg_color, "无法读取 MusicDL 音源清单。");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("收录 {} 个客户端", sources.len()));
            ui.hyperlink_to("查看清单来源", "https://github.com/CharlesPikachu/musicdl");
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.community.query)
                .hint_text("搜索音源名称或客户端")
                .desired_width(245.0),
        );
        let query = self.community.query.trim().to_lowercase();
        let community = CATALOG.as_ref().ok();
        egui::ScrollArea::vertical()
            .id_salt("musicdl-sources")
            .show(ui, |ui| {
                let mut group = "";
                let mut any = false;
                for source in sources.iter().filter(|source| {
                    source.name.to_lowercase().contains(&query)
                        || source.client.to_ascii_lowercase().contains(&query)
                }) {
                    any = true;
                    if group != source.group {
                        group = &source.group;
                        ui.add_space(7.0);
                        ui.heading(group);
                    }
                    let installed = source
                        .adapter
                        .as_ref()
                        .and_then(|id| self.providers.iter().position(|p| &p.id == id));
                    let available = community.and_then(|entries| {
                        entries.iter().find(|entry| {
                            source.community.as_deref() == Some(entry.name.as_str())
                                || entry
                                    .package
                                    .as_ref()
                                    .is_some_and(|p| source.adapter.as_ref() == Some(&p.id))
                        })
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(&source.name);
                        if let Some(index) = installed {
                            let provider = &self.providers[index];
                            ui.label(if provider.needs_configuration() {
                                "需要配置 Client ID"
                            } else if provider.can("search") && provider.can("stream") {
                                "已接入联搜"
                            } else {
                                "已接入浏览"
                            });
                            if ui.button("使用音源").clicked() {
                                self.select_source(index, ui.ctx());
                                self.page = Page::Online;
                            }
                        } else if let Some(entry) = available {
                            if let Some(package) = &entry.package {
                                if self.community.installing.as_deref() == Some(package.id.as_str())
                                {
                                    ui.spinner();
                                    ui.label("正在安装…");
                                } else if package.supports_current_platform() {
                                    if ui
                                        .add_enabled(
                                            !self.waiting_providers,
                                            egui::Button::new("安装音源"),
                                        )
                                        .clicked()
                                    {
                                        self.install_community_source(ui.ctx(), entry);
                                    }
                                } else {
                                    ui.label("当前平台暂无可用插件");
                                }
                            } else {
                                ui.label("暂无可用适配器");
                            }
                            ui.hyperlink_to("插件项目", &entry.repository);
                        } else if source
                            .adapter
                            .as_deref()
                            .is_some_and(crate::provider::is_starter)
                        {
                            if ui
                                .add_enabled(
                                    !self.waiting_providers,
                                    egui::Button::new("安装默认音源"),
                                )
                                .clicked()
                            {
                                self.refresh_sources(ui.ctx(), true);
                            }
                        } else {
                            ui.label("已收录 · 暂未接入");
                        }
                    })
                    .response
                    .on_hover_text(&source.client);
                }
                if !any {
                    ui.label("未找到匹配的音源。");
                }
            });
    }

    fn install_community_source(&mut self, ctx: &egui::Context, source: &CommunitySource) {
        let Some(package) = source.package.clone() else {
            return;
        };
        if self.waiting_providers || !package.supports_current_platform() {
            return;
        }
        self.waiting_providers = true;
        self.community.installing = Some(package.id.clone());
        let root = self.data_dir.join("plugins");
        let name = source.name.clone();
        self.send(ctx, move || {
            let result = Provider::install_community(&root, &package)
                .and_then(|()| Provider::discover(&root))
                .and_then(|providers| {
                    if providers.iter().any(|provider| provider.id == package.id) {
                        Ok(providers)
                    } else {
                        Err("已写入插件，但当前运行时无法加载。".into())
                    }
                });
            Event::CommunityInstalled { name, result }
        });
    }

    pub(super) fn receive_community_install(
        &mut self,
        name: String,
        result: Result<Vec<Provider>, String>,
    ) {
        self.community.installing = None;
        self.waiting_providers = false;
        match result {
            Ok(providers) => {
                self.replace_providers(providers);
                self.message(format!("{name}已安装，可在在线音乐中选择。"));
            }
            Err(error) => self.show_error(format!("{name}安装失败。{error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn musicdl_catalog_has_unique_clients_and_resolvable_adapters() {
        let catalog = MUSICDL.as_ref().unwrap();
        let clients: std::collections::HashSet<_> =
            catalog.iter().map(|source| &source.client).collect();
        assert_eq!(catalog.len(), 57);
        assert_eq!(clients.len(), catalog.len());
        let plugins = CATALOG
            .as_ref()
            .unwrap()
            .iter()
            .filter_map(|source| source.package.as_ref().map(|package| package.id.as_str()))
            .collect::<std::collections::HashSet<_>>();
        let builtins = crate::provider::Provider::builtin_public(std::path::Path::new("plugins"));
        let adapters: Vec<_> = catalog
            .iter()
            .filter_map(|source| source.adapter.as_deref())
            .collect();
        assert_eq!(adapters.len(), 18);
        for id in adapters {
            assert!(
                crate::provider::is_starter(id)
                    || plugins.contains(id)
                    || builtins.iter().any(|provider| provider.id == id),
                "unknown adapter {id}"
            );
        }
    }

    #[test]
    fn catalog_contains_pinned_packages_and_explains_unavailable_sources() {
        let sources = CATALOG.as_ref().unwrap();
        for name in [
            "酷我音乐",
            "千千音乐",
            "GD 音乐台",
            "Spotify",
            "喜马拉雅",
            "Navidrome／Subsonic",
            "WebDAV",
        ] {
            assert!(
                sources.iter().any(|source| source.name == name),
                "missing {name}"
            );
        }
        let mut names = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for source in sources {
            assert!(
                names.insert(source.name.as_str()),
                "duplicate: {}",
                source.name
            );
            assert!(
                !source.note.trim().is_empty(),
                "{} has no usage information",
                source.name
            );
            for link in
                std::iter::once(&source.repository).chain(source.alternate_repository.as_ref())
            {
                let repository = reqwest::Url::parse(link).unwrap();
                assert_eq!(repository.scheme(), "https");
                assert_eq!(repository.host_str(), Some("github.com"));
            }
            if let Some(package) = &source.package {
                assert!(
                    ids.insert(package.id.as_str()),
                    "duplicate package: {}",
                    package.id
                );
                assert_eq!(package.sha256.len(), 64);
                assert!(
                    package
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                );
                assert!(!package.platforms.is_empty());
                assert!(
                    package
                        .platforms
                        .iter()
                        .all(|platform| matches!(platform.as_str(), "windows" | "android"))
                );
            }
        }
        for id in ["kuwo", "qianqian", "gdstudio", "radio", "subsonic"] {
            assert!(ids.contains(id), "missing installer for {id}");
        }
    }
}
