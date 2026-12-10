use eframe::egui::{self, RichText, Ui};

use crate::{
    authorization::{
        AuthError, AuthorizationClient, Challenge, LoginChannel, PrivateRelease, PrivateUpdate,
        Profile, Session,
    },
    license_store::{StoredSession, Vault},
};

use super::{Event, MusicApp};

pub(super) struct LicensePanel {
    loaded: bool,
    busy: bool,
    channel: LoginChannel,
    target: String,
    challenge: Option<Challenge>,
    code: String,
    session: Option<Session>,
    team: Option<String>,
    profile: Option<Profile>,
    offer: Option<PrivateRelease>,
    status: Option<(String, bool)>,
}

impl Default for LicensePanel {
    fn default() -> Self {
        Self {
            loaded: false,
            busy: false,
            channel: LoginChannel::Email,
            target: String::new(),
            challenge: None,
            code: String::new(),
            session: None,
            team: None,
            profile: None,
            offer: None,
            status: None,
        }
    }
}

pub(super) enum LicenseEvent {
    Restored(Result<Option<StoredSession>, String>),
    Challenge(Result<Challenge, AuthError>),
    SignedIn(Result<(Session, bool), AuthError>),
    Profile(Result<Profile, AuthError>),
    Saved(Result<(), String>),
    SignedOut(Result<bool, String>),
    Checked(Result<PrivateUpdate, AuthError>),
}

impl MusicApp {
    pub(super) fn license_busy(&self) -> bool {
        self.license.busy
    }

    fn vault(&self) -> Vault {
        Vault::new(self.platform.clone(), self.data_dir.clone())
    }

    fn account_task(
        &mut self,
        ctx: &egui::Context,
        task: impl FnOnce() -> LicenseEvent + Send + 'static,
    ) {
        self.license.busy = true;
        self.send(ctx, move || Event::License(Box::new(task())));
    }

    fn restore_account(&mut self, ctx: &egui::Context) {
        self.license.loaded = true;
        let vault = self.vault();
        self.account_task(ctx, move || {
            LicenseEvent::Restored(vault.load().map_err(|e| format!("{e:#}")))
        });
    }

    fn request_code(&mut self, ctx: &egui::Context) {
        let channel = self.license.channel;
        let target = self.license.target.trim().to_owned();
        self.license.status = None;
        self.account_task(ctx, move || {
            LicenseEvent::Challenge(
                AuthorizationClient::new().and_then(|client| client.request_code(channel, &target)),
            )
        });
    }

    fn sign_in(&mut self, ctx: &egui::Context) {
        let Some(challenge) = self.license.challenge.clone() else {
            return;
        };
        let code = std::mem::take(&mut self.license.code);
        let vault = self.vault();
        self.account_task(ctx, move || {
            let result = AuthorizationClient::new()
                .and_then(|client| client.verify(&challenge, code.trim()))
                .map(|session| {
                    let saved = vault.save(&session, None).is_ok();
                    (session, saved)
                });
            LicenseEvent::SignedIn(result)
        });
    }

    fn refresh_profile(&mut self, ctx: &egui::Context) {
        let Some(session) = self.license.session.clone() else {
            return;
        };
        self.account_task(ctx, move || {
            LicenseEvent::Profile(
                AuthorizationClient::new().and_then(|client| client.profile(&session)),
            )
        });
    }

    fn store_team(&mut self, ctx: &egui::Context) {
        let Some(session) = self.license.session.clone() else {
            return;
        };
        let team = self.license.team.clone();
        let vault = self.vault();
        self.account_task(ctx, move || {
            LicenseEvent::Saved(
                vault
                    .save(&session, team.as_deref())
                    .map_err(|e| format!("{e:#}")),
            )
        });
    }

    fn sign_out(&mut self, ctx: &egui::Context) {
        let Some(session) = self.license.session.clone() else {
            return;
        };
        let vault = self.vault();
        self.account_task(ctx, move || {
            let result = vault.clear().map_err(|e| format!("{e:#}")).map(|()| {
                AuthorizationClient::new()
                    .and_then(|client| client.logout(&session))
                    .is_ok()
            });
            LicenseEvent::SignedOut(result)
        });
    }

    fn check_private(&mut self, ctx: &egui::Context) {
        let Some((session, team, build)) = self.license_context() else {
            return;
        };
        self.discard_private_update();
        self.license.offer = None;
        self.license.status = None;
        self.account_task(ctx, move || {
            LicenseEvent::Checked(
                AuthorizationClient::new().and_then(|client| client.check(&session, &team, build)),
            )
        });
    }

    pub(super) fn chosen_build(&self) -> anyhow::Result<u64> {
        #[cfg(target_os = "android")]
        return u64::try_from(self.platform.installed_build()?).map_err(Into::into);
        #[cfg(not(target_os = "android"))]
        {
            let value =
                option_env!("MYGO_UPDATE_BUILD").unwrap_or(include_str!("../../build-number.txt"));
            let build = value.trim().parse::<u64>()?;
            anyhow::ensure!((1..=2_100_000_000).contains(&build), "本机版本构建号无效");
            Ok(build)
        }
    }

    pub(super) fn license_context(&mut self) -> Option<(Session, String, u64)> {
        let session = self.license.session.clone()?;
        if session.is_expired() {
            self.clear_account();
            self.license.status = Some(("登录已过期，请重新登录。".into(), true));
            return None;
        }
        let team = self.license.team.clone()?;
        match self.chosen_build() {
            Ok(build) => Some((session, team, build)),
            Err(_) => {
                self.license.status = Some(("无法读取本机版本构建号。".into(), true));
                None
            }
        }
    }

    fn clear_account(&mut self) {
        self.license.session = None;
        self.license.profile = None;
        self.license.team = None;
        self.license.challenge = None;
        self.license.code.clear();
        self.license.offer = None;
        self.discard_private_update();
    }

    pub(super) fn license_error(&mut self, error: AuthError) {
        if error.is_unauthorized() {
            let cleared = self.vault().clear();
            self.clear_account();
            self.license.status = Some((
                if cleared.is_ok() {
                    "登录已过期，请重新登录。".into()
                } else {
                    "登录已过期，本机旧会话未能删除。请重新登录。".into()
                },
                true,
            ));
        } else {
            self.license.status = Some((error.to_string(), true));
        }
    }

    pub(super) fn receive_license(&mut self, ctx: &egui::Context, event: LicenseEvent) {
        self.license.busy = false;
        match event {
            LicenseEvent::Restored(Ok(Some(stored))) => {
                self.license.session = Some(stored.session);
                self.license.team = stored.team;
                self.refresh_profile(ctx);
            }
            LicenseEvent::Restored(Ok(None)) | LicenseEvent::Saved(Ok(())) => {}
            LicenseEvent::Restored(Err(error))
            | LicenseEvent::Saved(Err(error))
            | LicenseEvent::SignedOut(Err(error)) => {
                self.license.status = Some((error, true));
            }
            LicenseEvent::Challenge(Ok(challenge)) => {
                self.license.challenge = Some(challenge);
                self.license.code.clear();
                self.license.status = Some(("验证码已发送。".into(), false));
            }
            LicenseEvent::SignedIn(Ok((session, saved))) => {
                self.license.session = Some(session);
                self.license.challenge = None;
                self.license.target.clear();
                self.license.status = if saved {
                    None
                } else {
                    Some((
                        "已登录，无法加密保存会话。关闭应用后需重新登录。".into(),
                        true,
                    ))
                };
                self.refresh_profile(ctx);
            }
            LicenseEvent::Profile(Ok(profile)) => {
                let team = self
                    .license
                    .team
                    .as_ref()
                    .filter(|id| profile.teams.iter().any(|t| &t.id == *id))
                    .cloned()
                    .or_else(|| (profile.teams.len() == 1).then(|| profile.teams[0].id.clone()));
                let changed = team != self.license.team;
                self.license.team = team;
                self.license.profile = Some(profile);
                if changed {
                    self.license.offer = None;
                    self.discard_private_update();
                    self.store_team(ctx);
                }
            }
            LicenseEvent::SignedOut(Ok(revoked)) => {
                self.clear_account();
                let text = if revoked {
                    "已退出授权账号。"
                } else {
                    "已退出本机账号，服务端会话撤销未确认。"
                };
                self.license.status = Some((text.into(), !revoked));
            }
            LicenseEvent::Checked(Ok(offer)) => {
                let message = if offer.allowed {
                    if offer.has_download() {
                        "授权通过，可下载新版。"
                    } else {
                        "授权通过，这个版本暂无安装包。"
                    }
                } else {
                    decision_text(&offer.reason)
                };
                self.license.offer = if offer.has_download() {
                    offer.release
                } else {
                    None
                };
                self.license.status = Some((
                    message.into(),
                    !offer.allowed && offer.reason != "no_update",
                ));
            }
            LicenseEvent::Challenge(Err(error))
            | LicenseEvent::SignedIn(Err(error))
            | LicenseEvent::Profile(Err(error))
            | LicenseEvent::Checked(Err(error)) => self.license_error(error),
        }
    }

    pub(super) fn license_view(&mut self, ui: &mut Ui) {
        if !self.license.loaded {
            self.restore_account(ui.ctx());
        }
        if self
            .license
            .session
            .as_ref()
            .is_some_and(Session::is_expired)
        {
            let _ = self.vault().clear();
            self.clear_account();
            self.license.status = Some(("登录已过期，请重新登录。".into(), true));
        }
        let enabled = !self.license.busy && !self.updates.busy();
        ui.add_enabled_ui(enabled, |ui| {
            if self.license.session.is_none() {
                self.login_view(ui);
                return;
            }
            let mut picked = self.license.team.clone();
            if let Some(profile) = &self.license.profile {
                ui.label(format!("授权账号 {}", profile.account_label));
                if profile.teams.is_empty() {
                    ui.label("该账号还没有加入授权团队。");
                } else {
                    let label = profile
                        .teams
                        .iter()
                        .find(|team| Some(&team.id) == picked.as_ref())
                        .map_or("选择授权团队", |team| team.name.as_str());
                    egui::ComboBox::from_id_salt("license-team")
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            for team in &profile.teams {
                                ui.selectable_value(&mut picked, Some(team.id.clone()), &team.name);
                            }
                        });
                }
            }
            if self.license.team != picked {
                self.license.team = picked;
                self.license.offer = None;
                self.license.status = None;
                self.discard_private_update();
                self.store_team(ui.ctx());
            }
            ui.horizontal_wrapped(|ui| {
                let can_check = !self.license.busy
                    && self.license.profile.is_some()
                    && self.license.team.is_some();
                if ui
                    .add_enabled(can_check, egui::Button::new("用账号检查"))
                    .clicked()
                {
                    self.check_private(ui.ctx());
                }
                if ui
                    .add_enabled(!self.license.busy, egui::Button::new("刷新账号"))
                    .clicked()
                {
                    self.refresh_profile(ui.ctx());
                }
                if ui
                    .add_enabled(!self.license.busy, egui::Button::new("退出登录"))
                    .clicked()
                {
                    self.sign_out(ui.ctx());
                }
            });
        });
        if self.license.busy {
            ui.spinner();
        }
        if let Some((text, error)) = &self.license.status {
            ui.label(RichText::new(text).color(if *error {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().strong_text_color()
            }));
        }
        if let Some(offer) = self.license.offer.clone() {
            ui.separator();
            ui.heading(format!("授权版本 {}", offer.version));
            if let Some(date) = offer.published_at.as_deref() {
                ui.label(date.split('T').next().unwrap_or(date));
            }
            if self.private_offer_can_download(&offer.version)
                && ui
                    .add_enabled(enabled, egui::Button::new("下载授权更新"))
                    .clicked()
            {
                self.download_authorized(ui.ctx(), offer);
            }
        }
    }

    fn login_view(&mut self, ui: &mut Ui) {
        if self.license.challenge.is_some() {
            ui.add(
                egui::TextEdit::singleline(&mut self.license.code)
                    .hint_text("验证码")
                    .desired_width(160.0)
                    .password(true)
                    .char_limit(12),
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !self.license.code.trim().is_empty(),
                        egui::Button::new("登录"),
                    )
                    .clicked()
                {
                    self.sign_in(ui.ctx());
                }
                if ui.button("返回").clicked() {
                    self.license.challenge = None;
                    self.license.code.clear();
                    self.license.status = None;
                }
            });
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.license.channel, LoginChannel::Email, "邮箱登录");
            ui.selectable_value(&mut self.license.channel, LoginChannel::Sms, "手机号登录");
        });
        let hint = if self.license.channel == LoginChannel::Email {
            "邮箱地址"
        } else {
            "手机号"
        };
        ui.add(
            egui::TextEdit::singleline(&mut self.license.target)
                .hint_text(hint)
                .desired_width(280.0)
                .char_limit(254),
        );
        if ui
            .add_enabled(
                !self.license.target.trim().is_empty(),
                egui::Button::new("发送验证码"),
            )
            .clicked()
        {
            self.request_code(ui.ctx());
        }
    }
}

fn decision_text(reason: &str) -> &'static str {
    match reason {
        "no_update" => "当前团队暂无可用的新版本。",
        "inactive_member" => "该账号不在所选团队中。",
        "license_missing" | "no_license" => "所选团队尚未开通 MyGo 授权。",
        "license_inactive" => "所选团队的 MyGo 授权未生效。",
        "seat_required" | "seat_missing" | "no_seat" => "当前账号尚未分配到 MyGo 授权席位。",
        "use_expired" | "license_expired" => "所选团队的 MyGo 授权已到期。",
        "upgrade_ineligible" => "新版本超出了所选团队的升级权益期限。",
        _ => "当前团队没有此版本的升级权限。",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Platform;

    #[test]
    fn login_form_stays_within_a_narrow_phone_viewport() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = MusicApp::open_at(&ctx, Platform::default(), dir.path().into()).unwrap();
        app.license.target = "listener@example.test".into();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 640.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let right = ui.max_rect().right();
                    app.login_view(ui);
                    assert!(
                        ui.min_rect().right() <= right,
                        "login form exceeds the panel width"
                    );
                });
            },
        );
    }
}
