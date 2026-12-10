use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;

use eframe::egui::{self, RichText, Ui};

use crate::authorization::{
    AuthError, AuthorizationClient, Installation, PrivateDownload, PrivateRelease, PrivateUpdate,
    Session,
};
use crate::update::{
    self, Release, ReleaseList, UpdateAsset, UpdateClient, UpdateError, VerifiedDownload,
};

use super::view::accent_button;
use super::{Event, MusicApp};

#[derive(Default)]
pub(super) struct UpdatePanel {
    channel: UpdateChannel,
    checking: bool,
    history: bool,
    selection: Option<usize>,
    releases: Option<ReleaseList>,
    installation_offer: Option<PrivateRelease>,
    activity: Option<Arc<DownloadActivity>>,
    ready: Option<Ready>,
    installing: bool,
    status: Option<(String, bool)>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum UpdateChannel {
    #[default]
    Authorized,
    Public,
}

#[derive(Default)]
struct DownloadActivity {
    private: bool,
    cancel: AtomicBool,
    received: AtomicU64,
    total: AtomicU64,
}

struct Ready {
    file: Arc<VerifiedDownload>,
    hash: [u8; 32],
    version: String,
    authorized_build: Option<u64>,
}

enum PrivateIdentity {
    Installation(Installation),
    Account { session: Session, team: String },
}

pub(super) enum UpdateEvent {
    Checked(Result<Box<ReleaseList>, UpdateError>),
    InstallationChecked(Result<PrivateUpdate, AuthError>),
    Downloaded {
        result: Result<VerifiedDownload, UpdateError>,
        hash: [u8; 32],
        version: String,
    },
    PrivateDownloaded {
        result: Result<PrivateDownload, AuthError>,
        release: PrivateRelease,
        by_installation: bool,
    },
    Installed(Result<InstallOutcome, String>),
}

pub(super) enum InstallOutcome {
    #[cfg(target_os = "windows")]
    Restart,
    #[cfg(target_os = "android")]
    PermissionRequested,
    #[cfg(target_os = "android")]
    InstallerOpened,
}

impl UpdatePanel {
    pub(super) fn busy(&self) -> bool {
        self.checking || self.installing || self.activity.is_some()
    }

    fn selected(&self) -> Option<&Release> {
        let releases = self.releases.as_ref()?;
        if self.history {
            releases.history.get(self.selection?)
        } else {
            releases.latest.as_ref()
        }
    }

    fn status(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some((text.into(), error));
    }

    fn visible_ready(&self) -> Option<&Ready> {
        self.ready.as_ref().filter(|ready| {
            ready.authorized_build.is_some() == (self.channel == UpdateChannel::Authorized)
        })
    }
}

impl MusicApp {
    fn check_installation_update(&mut self, ctx: &egui::Context) {
        let Some(installation) = self.approval.approved_installation().cloned() else {
            return;
        };
        let Ok(build) = self.chosen_build() else {
            self.updates.status("无法读取本机版本构建号。", true);
            return;
        };
        self.discard_private_update();
        self.updates.checking = true;
        self.updates.status = None;
        self.send(ctx, move || {
            let result = AuthorizationClient::new()
                .and_then(|client| client.check_installation_update(&installation, build));
            Event::Update(Box::new(UpdateEvent::InstallationChecked(result)))
        });
    }

    fn check_updates(&mut self, ctx: &egui::Context) {
        self.updates.checking = true;
        self.updates.status = None;
        self.send(ctx, || {
            Event::Update(Box::new(UpdateEvent::Checked(
                UpdateClient::new().and_then(|c| c.check()).map(Box::new),
            )))
        });
    }

    fn download_update(&mut self, ctx: &egui::Context, asset: UpdateAsset, version: String) {
        let activity = Arc::new(DownloadActivity::default());
        let dir = self.data_dir.join("updates");
        self.updates.activity = Some(activity.clone());
        self.updates.ready = None;
        self.updates.status = None;
        self.send(ctx, move || {
            let result = UpdateClient::new().and_then(|client| {
                client.download(&asset, &dir, &activity.cancel, |progress| {
                    activity.total.store(progress.total, Ordering::Relaxed);
                    activity
                        .received
                        .store(progress.received, Ordering::Relaxed);
                })
            });
            Event::Update(Box::new(UpdateEvent::Downloaded {
                result,
                hash: *asset.sha256(),
                version,
            }))
        });
    }

    pub(super) fn discard_private_update(&mut self) {
        self.updates.installation_offer = None;
        if self
            .updates
            .ready
            .as_ref()
            .is_some_and(|ready| ready.authorized_build.is_some())
        {
            self.updates.ready = None;
        }
        if let Some(activity) = self
            .updates
            .activity
            .as_ref()
            .filter(|activity| activity.private)
        {
            activity.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn private_offer_can_download(&self, version: &str) -> bool {
        self.updates
            .visible_ready()
            .is_none_or(|ready| ready.version != version)
    }

    pub(super) fn download_authorized(&mut self, ctx: &egui::Context, release: PrivateRelease) {
        let Some((session, team, build)) = self.license_context() else {
            return;
        };
        self.download_private(
            ctx,
            release,
            PrivateIdentity::Account { session, team },
            build,
        );
    }

    fn download_private(
        &mut self,
        ctx: &egui::Context,
        release: PrivateRelease,
        identity: PrivateIdentity,
        build: u64,
    ) {
        let activity = Arc::new(DownloadActivity {
            private: true,
            ..DownloadActivity::default()
        });
        let dir = self.data_dir.join("updates");
        self.updates.activity = Some(activity.clone());
        self.updates.ready = None;
        self.updates.status = None;
        self.send(ctx, move || {
            let by_installation = matches!(identity, PrivateIdentity::Installation(_));
            let result = AuthorizationClient::new().and_then(|client| {
                let progress = |progress: update::DownloadProgress| {
                    activity.total.store(progress.total, Ordering::Relaxed);
                    activity
                        .received
                        .store(progress.received, Ordering::Relaxed);
                };
                match identity {
                    PrivateIdentity::Installation(installation) => client
                        .download_installation_update(
                            &installation,
                            build,
                            &release,
                            &dir,
                            &activity.cancel,
                            progress,
                        ),
                    PrivateIdentity::Account { session, team } => client.download(
                        &session,
                        &team,
                        build,
                        &release,
                        &dir,
                        &activity.cancel,
                        progress,
                    ),
                }
            });
            Event::Update(Box::new(UpdateEvent::PrivateDownloaded {
                result,
                release,
                by_installation,
            }))
        });
    }

    fn install_update(&mut self, ctx: &egui::Context) {
        let Some(ready) = self.updates.visible_ready() else {
            return;
        };
        let file = ready.file.clone();
        #[cfg(target_os = "windows")]
        let hash = ready.hash;
        #[cfg(target_os = "android")]
        let (platform, version, hash, expected_build) = (
            self.platform.clone(),
            ready.version.clone(),
            ready.hash,
            ready.authorized_build,
        );
        if !self.persist() {
            return;
        }
        self.updates.installing = true;
        self.updates.status = None;
        self.send(ctx, move || {
            #[cfg(target_os = "windows")]
            let result = update::windows::schedule_install(file.path(), &hash)
                .map(|()| InstallOutcome::Restart);
            #[cfg(target_os = "android")]
            let result = platform
                .install_apk(file.path(), &version, &hash, expected_build)
                .map(|outcome| match outcome {
                    crate::platform::AndroidInstallOutcome::PermissionRequested => {
                        InstallOutcome::PermissionRequested
                    }
                    crate::platform::AndroidInstallOutcome::InstallerOpened => {
                        InstallOutcome::InstallerOpened
                    }
                });
            #[cfg(not(any(target_os = "windows", target_os = "android")))]
            let result = {
                let _ = file;
                Err(anyhow::anyhow!("此平台暂不支持应用内安装"))
            };
            Event::Update(Box::new(UpdateEvent::Installed(
                result.map_err(|error| format!("{error:#}")),
            )))
        });
    }

    pub(super) fn receive_update(&mut self, ctx: &egui::Context, event: UpdateEvent) {
        match event {
            UpdateEvent::InstallationChecked(result) => {
                self.updates.checking = false;
                match result {
                    Ok(update) if update.allowed => {
                        self.updates.installation_offer = update.release;
                    }
                    Ok(update) => {
                        let message = match update.reason.as_str() {
                            "no_update" => "当前已是私有渠道的最新可用版本。",
                            "installation_pending" | "installation_revoked" => {
                                self.refresh_approval(ctx);
                                "设备授权状态已变更，正在重新检查。"
                            }
                            _ => "授权平台暂未提供适用于此设备的更新。",
                        };
                        self.updates.status(message, false);
                    }
                    Err(error) => {
                        if error.is_unauthorized() {
                            self.refresh_approval(ctx);
                        }
                        self.updates
                            .status(format!("检查授权更新失败 · {error}"), true);
                    }
                }
            }
            UpdateEvent::Checked(result) => {
                self.updates.checking = false;
                match result {
                    Ok(list) => {
                        self.updates.selection = None;
                        if list.latest.is_none() {
                            let message = if list
                                .history
                                .iter()
                                .any(|release| release.asset.is_some() && !release.prerelease)
                            {
                                "当前已是最新可安装的正式版。"
                            } else {
                                "更新渠道暂无适用于此平台的正式安装包。"
                            };
                            self.updates.status(message, false);
                        }
                        self.updates.releases = Some(*list);
                    }
                    Err(error) => self.updates.status(format!("检查更新失败 · {error}"), true),
                }
            }
            UpdateEvent::Downloaded {
                result,
                hash,
                version,
            } => {
                self.updates.activity = None;
                match result {
                    Ok(file) => {
                        self.updates.ready = Some(Ready {
                            file: Arc::new(file),
                            hash,
                            version,
                            authorized_build: None,
                        });
                        self.updates
                            .status("下载完成，文件大小和 SHA-256 校验通过。", false);
                    }
                    Err(UpdateError::Cancelled) => self.updates.status("已取消下载。", false),
                    Err(error) => self.updates.status(format!("下载失败 · {error}"), true),
                }
            }
            UpdateEvent::PrivateDownloaded {
                result,
                release,
                by_installation,
            } => {
                self.updates.activity = None;
                let still_authorized = if by_installation {
                    self.approval.approved_installation().is_some()
                } else {
                    self.license_context().is_some()
                };
                match result {
                    Ok(download) if still_authorized => {
                        self.updates.ready = Some(Ready {
                            file: Arc::new(download.file),
                            hash: download.sha256,
                            version: release.version,
                            authorized_build: Some(release.build),
                        });
                        let message = if download.server_digest_verified {
                            "授权下载完成，文件长度和服务端 SHA-256 校验通过。"
                        } else {
                            "授权下载完成，文件长度校验通过，安装前将再次检查文件完整性。"
                        };
                        self.updates.status(message, false);
                    }
                    Ok(_) => {}
                    Err(error) if error.is_cancelled() => {
                        self.updates.status("已取消下载。", false)
                    }
                    Err(error) if by_installation => {
                        self.refresh_approval(ctx);
                        self.updates
                            .status(format!("下载授权更新失败 · {error}"), true);
                    }
                    Err(error) => self.license_error(error),
                }
            }
            UpdateEvent::Installed(result) => {
                self.updates.installing = false;
                match result {
                    #[cfg(target_os = "windows")]
                    Ok(InstallOutcome::Restart) => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close)
                    }
                    #[cfg(target_os = "android")]
                    Ok(InstallOutcome::PermissionRequested) => self
                        .updates
                        .status("授予安装权限后，返回此页再次选择安装。", false),
                    #[cfg(target_os = "android")]
                    Ok(InstallOutcome::InstallerOpened) => self
                        .updates
                        .status("请在 Android 系统安装界面确认覆盖安装。", false),
                    Err(error) => self.updates.status(format!("安装失败 · {error}"), true),
                }
            }
        }
        let _ = ctx;
    }

    pub(super) fn update_view(&mut self, ui: &mut Ui) {
        ui.heading("应用更新");
        ui.label(format!("当前版本 v{}", update::CURRENT_VERSION));
        ui.add_space(8.0);
        ui.label(RichText::new("更新渠道").strong());
        let previous = self.updates.channel;
        ui.add_enabled_ui(!self.updates.busy() && !self.license_busy(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(
                    &mut self.updates.channel,
                    UpdateChannel::Authorized,
                    "私有渠道",
                );
                ui.radio_value(&mut self.updates.channel, UpdateChannel::Public, "公开渠道");
            });
        });
        if previous != self.updates.channel {
            self.updates.status = None;
        }
        let authorized = self.updates.channel == UpdateChannel::Authorized;
        ui.label(if authorized {
            "用本机设备授权检查管理员发布的版本。"
        } else {
            "检查 GitHub 上公开发布的版本。"
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.updates.busy() && !self.license_busy(),
                    accent_button("检查更新").min_size(egui::vec2(108.0, 38.0)),
                )
                .clicked()
            {
                if authorized {
                    self.check_installation_update(ui.ctx());
                } else {
                    self.updates.history = false;
                    self.check_updates(ui.ctx());
                }
            }
            if !authorized
                && ui
                    .add_enabled(
                        !self.updates.busy(),
                        egui::Button::selectable(self.updates.history, "版本历史"),
                    )
                    .clicked()
            {
                self.updates.history = !self.updates.history;
                self.updates.selection = None;
                if self.updates.history && self.updates.releases.is_none() {
                    self.check_updates(ui.ctx());
                }
            }
            if self.updates.checking || self.updates.installing {
                ui.spinner();
            }
        });
        if authorized && let Some(release) = self.updates.installation_offer.clone() {
            ui.label(format!("可用版本 v{}", release.version));
            if self.private_offer_can_download(&release.version)
                && ui
                    .add_enabled(
                        !self.updates.busy() && !self.license_busy(),
                        egui::Button::new("下载授权更新"),
                    )
                    .clicked()
                && let Some(installation) = self.approval.approved_installation().cloned()
            {
                match self.chosen_build() {
                    Ok(build) => self.download_private(
                        ui.ctx(),
                        release,
                        PrivateIdentity::Installation(installation),
                        build,
                    ),
                    Err(_) => self.updates.status("无法读取本机版本构建号。", true),
                }
            }
        }
        if let Some((message, error)) = &self.updates.status {
            ui.label(RichText::new(message).color(if *error {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().strong_text_color()
            }));
        }
        if let Some(activity) = &self.updates.activity {
            let bytes = activity.received.load(Ordering::Relaxed);
            let total = activity.total.load(Ordering::Relaxed);
            let fraction = if total > 0 {
                bytes as f32 / total as f32
            } else {
                0.0
            };
            ui.add(egui::ProgressBar::new(fraction).text(format!(
                "下载 {} / {}",
                size_text(bytes),
                size_text(total)
            )));
            let pending = activity.cancel.load(Ordering::Relaxed);
            if ui
                .add_enabled(
                    !pending,
                    egui::Button::new(if pending {
                        "正在取消"
                    } else {
                        "取消下载"
                    }),
                )
                .clicked()
            {
                activity.cancel.store(true, Ordering::Relaxed);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        if let Some(version) = self
            .updates
            .visible_ready()
            .map(|ready| ready.version.clone())
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("安装包 v{version}"));
                let label = if cfg!(target_os = "windows") {
                    "安装并重启"
                } else {
                    "继续安装"
                };
                if ui
                    .add_enabled(
                        !self.updates.busy() && !self.license_busy(),
                        egui::Button::new(label),
                    )
                    .clicked()
                {
                    self.install_update(ui.ctx());
                }
                if ui
                    .add_enabled(!self.updates.busy(), egui::Button::new("移除下载"))
                    .clicked()
                {
                    self.updates.ready = None;
                    self.updates.status = None;
                }
            });
        }
        if authorized {
            ui.collapsing("用账号检查私有更新", |ui| self.license_view(ui));
            return;
        }
        if self.updates.history
            && let Some(list) = &self.updates.releases
        {
            if list.history.is_empty() {
                ui.label("暂无此更新渠道的版本记录。");
            }
            for (index, entry) in list.history.iter().enumerate() {
                let label = if entry.prerelease {
                    format!("v{} · 预发行", entry.version)
                } else {
                    format!("v{}", entry.version)
                };
                if ui
                    .selectable_label(self.updates.selection == Some(index), label)
                    .clicked()
                {
                    self.updates.selection = Some(index);
                }
            }
        }
        if let Some(release) = self.updates.selected().cloned() {
            ui.separator();
            ui.heading(format!("v{}", release.version));
            if release.title != release.tag && release.title != release.version {
                ui.label(&release.title);
            }
            if let Some(date) = release.published_at.as_deref() {
                ui.label(date.split('T').next().unwrap_or(date));
            }
            if !self.updates.history
                && let Some(asset) = release.asset
                && self
                    .updates
                    .visible_ready()
                    .is_none_or(|ready| ready.version != release.version)
                && ui
                    .add_enabled(
                        !self.updates.busy(),
                        egui::Button::new(format!("下载更新 · {}", size_text(asset.size()))),
                    )
                    .clicked()
            {
                self.download_update(ui.ctx(), asset, release.version);
            }
            ui.hyperlink_to(
                "在 GitHub 查看发布说明",
                format!(
                    "https://github.com/{}/releases/tag/{}",
                    update::REPOSITORY,
                    release.tag
                ),
            );
            if !release.notes.trim().is_empty() {
                ui.label(&release.notes);
            }
        }
    }
}

fn size_text(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}
