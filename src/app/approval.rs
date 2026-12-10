use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::authorization::{
    AuthorizationClient, Installation, InstallationStatus, InstallationVault,
};
use crate::platform::{APP_NAME, Platform};

use super::{Event, MusicApp};

const RETRY_AFTER: Duration = Duration::from_secs(5);

pub(super) struct ApprovalPanel {
    vault: InstallationVault,
    installation: Option<Installation>,
    busy: bool,
    next_check: Option<Instant>,
    error: Option<String>,
}

pub(super) struct ApprovalEvent {
    installation: Option<Installation>,
    result: anyhow::Result<InstallationStatus>,
}

impl ApprovalPanel {
    pub(super) fn new(platform: Platform, data_dir: PathBuf) -> Self {
        let vault = InstallationVault::new(platform, data_dir);
        let (installation, error) = match vault.load_or_create() {
            Ok(installation) => (Some(installation), None),
            Err(_) => (None, Some("无法读取或保存本机授权记录。".into())),
        };
        Self {
            vault,
            installation,
            busy: false,
            next_check: Some(Instant::now()),
            error,
        }
    }

    fn status(&self) -> InstallationStatus {
        self.installation
            .as_ref()
            .map_or(InstallationStatus::Unregistered, Installation::status)
    }

    pub(super) fn approved_installation(&self) -> Option<&Installation> {
        self.installation
            .as_ref()
            .filter(|installation| installation.status() == InstallationStatus::Approved)
    }
}

impl MusicApp {
    pub(super) fn poll_approval(&mut self, ctx: &egui::Context) {
        if !self.approval.busy
            && let Some(next_check) = self.approval.next_check
        {
            let delay = next_check.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                self.refresh_approval(ctx);
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }

    pub(super) fn refresh_approval(&mut self, ctx: &egui::Context) {
        if self.approval.busy {
            return;
        }
        self.approval.next_check = None;
        self.approval.busy = true;
        let vault = self.approval.vault.clone();
        let cached = self.approval.installation.clone();
        let build = self.chosen_build();
        #[cfg(target_os = "android")]
        let platform = self.platform.clone();
        self.send(ctx, move || {
            #[cfg(target_os = "android")]
            let (device_name, device_type) = if platform.is_television().unwrap_or(false) {
                ("imusic · Android TV", "tv")
            } else {
                ("imusic · Android", "phone")
            };
            #[cfg(not(target_os = "android"))]
            let (device_name, device_type) = ("imusic · Windows", "desktop");
            let mut installation = None;
            let result = (|| {
                let receipt = match cached {
                    Some(receipt) => receipt,
                    None => vault.load_or_create()?,
                };
                let receipt = installation.insert(receipt);
                let client = AuthorizationClient::new()?;
                vault.refresh(&client, receipt, device_name, device_type, build?)
            })();
            Event::Approval(Box::new(ApprovalEvent {
                installation,
                result,
            }))
        });
    }

    pub(super) fn receive_approval(&mut self, ctx: &egui::Context, event: ApprovalEvent) {
        let was_approved = self.approval.approved_installation().is_some();
        self.approval.busy = false;
        if event.result.is_ok()
            || event.installation.as_ref().is_some_and(|installation| {
                was_approved || installation.status() != InstallationStatus::Approved
            })
        {
            self.approval.installation = event.installation;
        }
        let is_approved = self.approval.approved_installation().is_some();
        for provider in &mut self.providers {
            provider.set_jamendo_installation(self.approval.approved_installation());
        }
        self.approval.next_check = (!is_approved).then(|| Instant::now() + RETRY_AFTER);
        self.approval.error = event
            .result
            .err()
            .map(|_| "暂时无法确认授权状态。请检查网络连接，应用会自动重试。".to_owned());

        if !was_approved && is_approved {
            self.refresh_sources(ctx, true);
        } else if was_approved && !is_approved {
            self.close_source_account();
            self.player.pause();
            self.load_ticket += 1;
            self.waiting_track = false;
            self.discard_private_update();
        }
    }

    pub(super) fn render_approval(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::same(20)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading(APP_NAME);
                    ui.add_space(16.0);
                    if self.approval.status() == InstallationStatus::Revoked {
                        ui.heading("授权已撤销");
                        ui.label("请联系管理员重新批准这台设备。");
                    } else {
                        ui.heading("等待管理员授权");
                        ui.label("应用会为这台设备提交授权申请，管理员批准后会自动进入音乐界面。");
                    }
                    if let Some(id) = self
                        .approval
                        .installation
                        .as_ref()
                        .and_then(Installation::id)
                    {
                        ui.label("申请编号");
                        ui.code(id);
                        if ui.button("复制申请编号").clicked() {
                            ctx.copy_text(id.to_owned());
                        }
                    }
                    if let Some(error) = &self.approval.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    if self.approval.busy {
                        ui.spinner();
                        ui.label("正在检查授权状态…");
                    }
                    if ui
                        .add_enabled(!self.approval.busy, egui::Button::new("刷新授权状态"))
                        .clicked()
                    {
                        self.refresh_approval(ctx);
                    }
                });
            });
    }
}
