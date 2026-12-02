//! Sign-in screen: handle or e-mail plus an app password.

use egui::{Key, RichText, ScrollArea, TextEdit, Ui, vec2};

use super::theme;
use super::widgets;
use crate::app::App;

const APP_PASSWORDS: &str = "https://bsky.app/settings/app-passwords";

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = theme::pal(ui);
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(p.bg))
        .show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_space((ui.available_height() * 0.08).min(70.0));
                widgets::centered(ui, 420.0, |ui| form(app, ui));
            });
        });
}

fn form(app: &mut App, ui: &mut Ui) {
    let p = theme::pal(ui);
    let mut submit = false;
    let mut cancel = false;
    let mut open_help = false;
    let signed_in = app.signed_in();
    let Some(l) = app.login.as_mut() else { return };

    ui.vertical_centered(|ui| {
        ui.label(RichText::new("aerie").size(40.0).strong().color(p.accent));
        ui.label(RichText::new("A light desktop client for Bluesky").color(p.muted));
    });
    ui.add_space(18.0);
    egui::Frame::new()
        .fill(p.card)
        .stroke(egui::Stroke::new(1.0, p.line))
        .corner_radius(14)
        .inner_margin(20)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new("Sign in").size(19.0).strong());

            ui.label(RichText::new("Handle or e-mail").color(p.muted));
            let id = ui.add_enabled(
                !l.busy,
                TextEdit::singleline(&mut l.identifier)
                    .hint_text("name.bsky.social")
                    .desired_width(f32::INFINITY),
            );
            ui.label(RichText::new("App password").color(p.muted));
            let pw = ui.add_enabled(
                !l.busy,
                TextEdit::singleline(&mut l.password)
                    .password(true)
                    .hint_text("xxxx-xxxx-xxxx-xxxx")
                    .desired_width(f32::INFINITY),
            );
            let mut code_enter = false;
            if l.need_code {
                ui.label(RichText::new("Sign-in code from your e-mail").color(p.muted));
                let code = ui.add_enabled(
                    !l.busy,
                    TextEdit::singleline(&mut l.code)
                        .hint_text("XXXXX-XXXXX")
                        .desired_width(f32::INFINITY),
                );
                code_enter = code.lost_focus();
            }
            ui.collapsing("Use another server", |ui| {
                ui.add_enabled(
                    !l.busy,
                    TextEdit::singleline(&mut l.server)
                        .hint_text("https://your-server.example")
                        .desired_width(f32::INFINITY),
                );
                ui.label(
                    RichText::new(
                        "Only needed if you host your own account. Leave empty otherwise.",
                    )
                    .small()
                    .color(p.muted),
                );
            });

            let enter = (id.lost_focus() || pw.lost_focus() || code_enter)
                && ui.input(|i| i.key_pressed(Key::Enter));
            if let Some(e) = &l.error {
                ui.colored_label(p.danger, e);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let can = !l.busy && !l.identifier.trim().is_empty() && !l.password.is_empty();
                let btn = egui::Button::new(
                    RichText::new("Sign in")
                        .strong()
                        .color(egui::Color32::WHITE),
                )
                .fill(if can {
                    p.accent
                } else {
                    p.accent.linear_multiply(0.4)
                })
                .corner_radius(egui::CornerRadius::same(16))
                .min_size(vec2(110.0, 34.0));
                if ui.add_enabled(can, btn).clicked() || (can && enter) {
                    submit = true;
                }
                if l.busy {
                    ui.spinner();
                }
                if !l.first_run || signed_in {
                    if ui
                        .add_enabled(!l.busy, egui::Button::new("Cancel"))
                        .clicked()
                    {
                        cancel = true;
                    }
                } else if ui
                    .add_enabled(!l.busy, egui::Button::new("Browse without an account"))
                    .clicked()
                {
                    cancel = true;
                }
            });
        });

    ui.add_space(14.0);
    ui.label(
        RichText::new(
            "Use an app password, never your main password. Create one in Bluesky under \
             Settings, Privacy and security, App passwords. aerie keeps it only in your \
             operating system's credential store.",
        )
        .color(p.muted),
    );
    if ui.link("Open the app password page").clicked() {
        open_help = true;
    }
    if open_help {
        app.open_url(APP_PASSWORDS);
    }
    if submit {
        app.submit_login();
    }
    if cancel {
        app.cancel_login();
    }
}
