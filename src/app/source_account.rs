use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use eframe::egui::{self, Color32, Context, RichText};
use qrcodegen::{QrCode, QrCodeEcc};

use crate::provider::{Account, LoginInteraction, LoginPrompt};

use super::{Event, MusicApp, OnlineRequest, Page};
use crate::provider::{CatalogEntry, CatalogKind};

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    generation: u64,
    title: String,
    account: Option<Account>,
    busy: bool,
    cancel: Option<Arc<AtomicBool>>,
    status: String,
    qr_value: String,
    qr: Option<egui::TextureHandle>,
}

pub(super) enum Update {
    Checked(u64, bool, Result<Option<Account>, String>),
    Prompt(u64, LoginPrompt),
    Account(u64, Result<Option<Account>, String>),
}

impl MusicApp {
    pub(super) fn open_source_account(&mut self, ctx: &Context, scan_if_signed_out: bool) {
        let Some(provider) = self
            .source
            .and_then(|i| self.providers.get(i))
            .filter(|p| p.can_sign_in())
            .cloned()
        else {
            return;
        };
        self.close_source_account();
        let panel = &mut self.source_account;
        panel.open = true;
        panel.title = provider.name.clone();
        panel.busy = true;
        panel.status = "正在检查账户状态…".into();
        let generation = panel.generation;
        self.send(ctx, move || {
            Event::SourceAccount(Update::Checked(
                generation,
                scan_if_signed_out,
                provider.account(),
            ))
        });
    }

    pub(super) fn close_source_account(&mut self) {
        if let Some(cancel) = self.source_account.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let generation = self.source_account.generation.wrapping_add(1);
        self.source_account = Panel {
            generation,
            ..Panel::default()
        };
    }

    fn change_source_account(&mut self, ctx: &Context, sign_in: bool) {
        let Some(provider) = self
            .source
            .and_then(|i| self.providers.get(i))
            .filter(|p| p.can_sign_in())
            .cloned()
        else {
            return;
        };
        let panel = &mut self.source_account;
        if panel.busy {
            return;
        }
        panel.busy = true;
        panel.status = if sign_in {
            "正在获取登录二维码…"
        } else {
            "正在退出此音源…"
        }
        .into();
        let generation = panel.generation;
        if sign_in {
            let cancel = Arc::new(AtomicBool::new(false));
            panel.cancel = Some(cancel.clone());
            let sender = self.tx.clone();
            let repaint = ctx.clone();
            let interaction = LoginInteraction {
                cancel,
                show: Arc::new(move |prompt| {
                    let _ = sender.send(Event::SourceAccount(Update::Prompt(generation, prompt)));
                    repaint.request_repaint();
                }),
            };
            self.send(ctx, move || {
                Event::SourceAccount(Update::Account(
                    generation,
                    provider.sign_in(interaction).map(Some),
                ))
            });
        } else {
            self.send(ctx, move || {
                Event::SourceAccount(Update::Account(
                    generation,
                    provider.sign_out().map(|()| None),
                ))
            });
        }
    }

    pub(super) fn receive_source_account(&mut self, ctx: &Context, update: Update) {
        let panel = &mut self.source_account;
        let generation = match &update {
            Update::Checked(generation, _, _)
            | Update::Prompt(generation, _)
            | Update::Account(generation, _) => *generation,
        };
        if !panel.open || generation != panel.generation {
            return;
        }
        match update {
            Update::Checked(_, scan_if_signed_out, result) => {
                panel.busy = false;
                match result {
                    Ok(account) => {
                        panel.account = account;
                        panel.status.clear();
                        if scan_if_signed_out && panel.account.is_none() {
                            self.change_source_account(ctx, true);
                        }
                    }
                    Err(_) => panel.status = "暂时无法确认账户状态，请稍后重试。".into(),
                }
            }
            Update::Prompt(_, prompt) => {
                if !prompt.text.is_empty() {
                    panel.status = prompt.text;
                }
                if !prompt.qr.is_empty() && prompt.qr != panel.qr_value {
                    let image = qr_image(&prompt.qr);
                    panel.qr_value = prompt.qr;
                    panel.qr = image.map(|image| {
                        ctx.load_texture("source-sign-in", image, egui::TextureOptions::NEAREST)
                    });
                    if panel.qr.is_none() {
                        panel.status = "无法显示二维码，请重新发起登录。".into();
                    }
                }
            }
            Update::Account(_, result) => {
                panel.busy = false;
                let signing_in = panel.cancel.take().is_some();
                panel.qr = None;
                panel.qr_value.clear();
                match result {
                    Ok(account) => {
                        let refresh = signing_in || panel.account.is_some() != account.is_some();
                        panel.account = account;
                        panel.status.clear();
                        if refresh && matches!(self.remote_request, Some(OnlineRequest::Home)) {
                            self.load_catalog(ctx, OnlineRequest::Home, 0);
                        }
                    }
                    Err(message) => {
                        panel.status = if message.contains("过期")
                            || message.to_lowercase().contains("expired")
                        {
                            "二维码已过期，请重新生成。"
                        } else if signing_in {
                            "扫码未完成。请检查网络并重新生成二维码。"
                        } else {
                            "暂时无法确认账户状态，请稍后重试。"
                        }
                        .into();
                    }
                }
            }
        }
    }

    pub(super) fn render_source_account(&mut self, ctx: &Context) {
        if !self.source_account.open {
            return;
        }
        let mut close = false;
        let mut browse_account = None;
        let response = egui::Modal::new(egui::Id::new("imusic-source-account")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 58.0).clamp(230.0, 330.0));
            ui.heading(&self.source_account.title);
            if let Some(account) = &self.source_account.account {
                ui.label(
                    RichText::new(if account.name.is_empty() {
                        "已登录"
                    } else {
                        &account.name
                    })
                    .strong(),
                );
                if !account.page.is_empty() && ui.button("打开个人曲库").clicked() {
                    browse_account = Some(account.page.clone());
                }
            }
            if !self.source_account.status.is_empty() {
                ui.label(&self.source_account.status);
            }
            if let Some(qr) = &self.source_account.qr {
                ui.add(egui::Image::new(qr).fit_to_exact_size(egui::vec2(218.0, 218.0)));
                ui.label("请在手机上确认授权");
            } else if self.source_account.busy {
                ui.spinner();
            }
            ui.horizontal_wrapped(|ui| {
                if !self.source_account.busy {
                    let sign_in = self.source_account.account.is_none();
                    if ui
                        .button(if sign_in {
                            "扫码登录"
                        } else {
                            "退出登录"
                        })
                        .clicked()
                    {
                        self.change_source_account(ctx, sign_in);
                    }
                }
                if ui
                    .button(if self.source_account.cancel.is_some() {
                        "取消登录"
                    } else {
                        "关闭"
                    })
                    .clicked()
                {
                    close = true;
                }
            });
        });
        if close || response.should_close() || browse_account.is_some() {
            self.close_source_account();
        }
        if let Some(page) = browse_account
            && self
                .source
                .and_then(|i| self.providers.get(i))
                .is_some_and(|p| p.can("browse"))
        {
            self.page = Page::Online;
            self.browse_online(
                ctx,
                OnlineRequest::Open(CatalogEntry {
                    id: page,
                    name: "个人曲库".into(),
                    description: String::new(),
                    image_url: String::new(),
                    kind: CatalogKind::Browse,
                }),
            );
        }
    }
}

fn qr_image(payload: &str) -> Option<egui::ColorImage> {
    let qr = QrCode::encode_text(payload, QrCodeEcc::Medium).ok()?;
    let size = qr.size();
    let side = (size + 8) as usize;
    let mut pixels = vec![Color32::WHITE; side * side];
    for row in 0..size {
        for col in 0..size {
            if qr.get_module(col, row) {
                pixels[(row + 4) as usize * side + (col + 4) as usize] = Color32::BLACK;
            }
        }
    }
    Some(egui::ColorImage::new([side, side], pixels))
}
