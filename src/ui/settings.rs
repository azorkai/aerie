//! Settings window: accounts, appearance, content, about.

use egui::{RichText, Ui};

use super::theme;
use crate::app::App;
use crate::store::ThemeChoice;

const LICENSE_NOTE: &str = "MIT or Apache-2.0";

pub fn show(app: &mut App, ui: &mut Ui) {
    if !app.settings_open {
        return;
    }
    let p = theme::pal(ui);
    let ctx = ui.ctx().clone();
    let mut open = true;
    let mut theme_pick = None;
    let mut sensitive = app.cfg.settings.show_sensitive;
    let mut switch = None;
    let mut add = false;
    let mut sign_out = false;
    let mut reauth = false;

    egui::Window::new("Settings")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(420.0)
        .show(&ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new("Accounts").strong().size(16.0));
            if app.cfg.accounts.is_empty() {
                ui.label(RichText::new("You are browsing without an account.").color(p.muted));
            }
            let active = app.account.as_ref().map(|a| a.id.clone());
            for a in &app.cfg.accounts {
                ui.horizontal(|ui| {
                    let is_active = active.as_deref() == Some(a.did.as_str());
                    ui.label(RichText::new(format!("@{}", a.handle)).strong());
                    if is_active {
                        ui.label(RichText::new("active").small().color(p.accent));
                    } else if ui.small_button("Switch").clicked() {
                        switch = Some(a.did.clone());
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui.button("Add account").clicked() {
                    add = true;
                }
                if app.account.is_some() {
                    if app.expired && ui.button("Sign in again").clicked() {
                        reauth = true;
                    }
                    if ui.button("Sign out").clicked() {
                        sign_out = true;
                    }
                }
            });
            ui.separator();

            ui.label(RichText::new("Appearance").strong().size(16.0));
            ui.horizontal(|ui| {
                let cur = app.cfg.settings.theme;
                for (t, name) in [
                    (ThemeChoice::System, "System"),
                    (ThemeChoice::Light, "Light"),
                    (ThemeChoice::Dark, "Dark"),
                ] {
                    if ui.selectable_label(cur == t, name).clicked() {
                        theme_pick = Some(t);
                    }
                }
            });
            ui.separator();

            ui.label(RichText::new("Content").strong().size(16.0));
            ui.checkbox(&mut sensitive, "Show sensitive images without a warning");
            ui.separator();

            ui.label(RichText::new("About").strong().size(16.0));
            ui.label(format!("aerie {}", env!("CARGO_PKG_VERSION")));
            let mem = crate::sysinfo::working_set_bytes()
                .map(|b| format!("{:.0} MB", b as f64 / 1_048_576.0))
                .unwrap_or_else(|| "unknown".into());
            ui.label(format!("Memory in use: {mem}"));
            ui.label(format!("License: {LICENSE_NOTE}"));
            ui.label(
                RichText::new(
                    "aerie is an independent project and is not affiliated with Bluesky PBC.",
                )
                .small()
                .color(p.muted),
            );
        });

    if !open {
        app.settings_open = false;
    }
    if let Some(t) = theme_pick {
        app.set_theme(t);
    }
    if sensitive != app.cfg.settings.show_sensitive {
        app.set_show_sensitive(sensitive);
    }
    if let Some(d) = switch {
        app.switch_account(&d);
    }
    if add {
        app.settings_open = false;
        app.start_add_account();
    }
    if reauth {
        app.settings_open = false;
        app.reauthenticate();
    }
    if sign_out {
        app.settings_open = false;
        app.sign_out();
    }
}
