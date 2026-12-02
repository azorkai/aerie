//! egui views.

mod compose;
mod feed;
mod login;
mod notifications;
pub mod post;
mod profile;
pub mod rich;
mod search;
mod settings;
pub mod theme;
mod thread;
mod viewer;
pub mod widgets;

use egui::{Align, Color32, CornerRadius, Layout, RichText, Sense, Stroke, vec2};

use crate::app::{App, Screen};
use post::Act;
use theme::Palette;

/// Below this window width the sidebar becomes a top bar.
const NARROW: f32 = 760.0;
/// Reading column width.
pub const COLUMN: f32 = 640.0;

pub fn window_icon() -> egui::IconData {
    let bytes = include_bytes!("../../assets/icon-256.png");
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            egui::IconData {
                width: rgba.width(),
                height: rgba.height(),
                rgba: rgba.into_raw(),
            }
        }
        Err(_) => egui::IconData::default(),
    }
}

pub fn root(app: &mut App, ui: &mut egui::Ui) {
    if app.login.is_some() {
        login::show(app, ui);
        toasts(app, ui);
        return;
    }
    let p = theme::pal(ui);
    let narrow = ui.available_width() < NARROW;
    if narrow {
        top_bar(app, ui, p);
    } else {
        sidebar(app, ui, p);
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(p.bg))
        .show(ui, |ui| {
            if app.expired {
                expired_banner(app, ui, p);
            }
            screen(app, ui, p);
        });
    compose::show(app, ui);
    settings::show(app, ui);
    viewer::show(app, ui);
    toasts(app, ui);
}

fn screen(app: &mut App, ui: &mut egui::Ui, p: Palette) {
    let depth = app.stack.len();
    if depth > 1 {
        nav_bar(app, ui, p);
    }
    match app.current() {
        Screen::Home => feed::show(app, ui),
        Screen::Search => search::show(app, ui),
        Screen::Notifications => notifications::show(app, ui),
        Screen::Thread(_) => thread::show(app, ui),
        Screen::Profile(_) => profile::show(app, ui),
    }
}

fn nav_bar(app: &mut App, ui: &mut egui::Ui, p: Palette) {
    widgets::centered(ui, COLUMN, |ui| {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            if ui.button("\u{2190} Back").clicked() {
                app.back();
            }
            let title = match app.current() {
                Screen::Thread(_) => "Post",
                Screen::Profile(_) => "Profile",
                _ => "",
            };
            ui.label(RichText::new(title).strong().color(p.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Refresh").clicked() {
                    app.refresh();
                }
            });
        });
        ui.add_space(4.0);
    });
}

fn expired_banner(app: &mut App, ui: &mut egui::Ui, p: Palette) {
    egui::Frame::new()
        .fill(p.danger.linear_multiply(0.15))
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(
                    p.danger,
                    "Your session expired. Sign in again to keep posting.",
                );
                if ui.button("Sign in").clicked() {
                    app.reauthenticate();
                }
            });
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nav {
    Home,
    Search,
    Alerts,
    Profile,
}

fn current_nav(app: &App) -> Option<Nav> {
    match app.stack.first() {
        Some(Screen::Home) => Some(Nav::Home),
        Some(Screen::Search) => Some(Nav::Search),
        Some(Screen::Notifications) => Some(Nav::Alerts),
        Some(Screen::Profile(_)) if app.stack.len() == 1 => Some(Nav::Profile),
        _ => None,
    }
}

fn go(app: &mut App, n: Nav) {
    match n {
        Nav::Home => {
            if matches!(app.stack.as_slice(), [Screen::Home]) {
                // A second click on Home scrolls to the top and reloads.
                app.show_new_posts();
            }
            app.go_home();
        }
        Nav::Search => app.go_search(),
        Nav::Alerts => app.go_notifications(),
        Nav::Profile => app.open_own_profile(),
    }
}

fn nav_label(app: &App, n: Nav) -> String {
    match n {
        Nav::Home => "Home".into(),
        Nav::Search => "Search".into(),
        Nav::Alerts if app.notifs.unread > 0 => format!("Notifications ({})", app.notifs.unread),
        Nav::Alerts => "Notifications".into(),
        Nav::Profile => "Profile".into(),
    }
}

fn sidebar(app: &mut App, ui: &mut egui::Ui, p: Palette) {
    egui::Panel::left("sidebar")
        .exact_size(212.0)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(egui::Margin::symmetric(14, 16)),
        )
        .show(ui, |ui| {
            ui.label(RichText::new("aerie").size(26.0).strong().color(p.accent));
            ui.add_space(14.0);
            let active = current_nav(app);
            for n in [Nav::Home, Nav::Search, Nav::Alerts, Nav::Profile] {
                if n == Nav::Profile && !app.signed_in() {
                    continue;
                }
                if nav_item(ui, p, &nav_label(app, n), active == Some(n)).clicked() {
                    go(app, n);
                }
            }
            if nav_item(ui, p, "Settings", false).clicked() {
                app.settings_open = true;
            }
            ui.add_space(12.0);
            let new_post =
                egui::Button::new(RichText::new("New post").strong().color(Color32::WHITE))
                    .fill(p.accent)
                    .corner_radius(CornerRadius::same(18))
                    .min_size(vec2(ui.available_width(), 36.0));
            if ui.add(new_post).clicked() {
                if app.signed_in() {
                    app.open_compose();
                } else {
                    app.start_add_account();
                }
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                account_chip(app, ui, p);
            });
        });
}

fn nav_item(ui: &mut egui::Ui, p: Palette, text: &str, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if active || resp.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(10),
            if active {
                p.card_hover
            } else {
                p.card_hover.linear_multiply(0.6)
            },
        );
    }
    ui.painter().text(
        rect.left_center() + vec2(12.0, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(16.0),
        if active { p.text } else { p.muted },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn account_chip(app: &mut App, ui: &mut egui::Ui, p: Palette) {
    match app.account.clone() {
        Some(a) => {
            ui.label(
                RichText::new(format!("@{}", a.handle))
                    .small()
                    .color(p.muted),
            );
        }
        None => {
            if ui.button("Sign in").clicked() {
                app.start_add_account();
            }
            ui.label(
                RichText::new("Browsing without an account")
                    .small()
                    .color(p.muted),
            );
        }
    }
}

fn top_bar(app: &mut App, ui: &mut egui::Ui, p: Palette) {
    egui::Panel::top("top_bar")
        .frame(
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(egui::Margin::symmetric(10, 6)),
        )
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("aerie").size(18.0).strong().color(p.accent));
                let active = current_nav(app);
                for n in [Nav::Home, Nav::Search, Nav::Alerts, Nav::Profile] {
                    if n == Nav::Profile && !app.signed_in() {
                        continue;
                    }
                    let label = nav_label(app, n);
                    let text = RichText::new(label).color(if active == Some(n) {
                        p.text
                    } else {
                        p.muted
                    });
                    if ui.selectable_label(active == Some(n), text).clicked() {
                        go(app, n);
                    }
                }
                if ui
                    .selectable_label(false, RichText::new("Settings").color(p.muted))
                    .clicked()
                {
                    app.settings_open = true;
                }
                if ui.button("New post").clicked() {
                    if app.signed_in() {
                        app.open_compose();
                    } else {
                        app.start_add_account();
                    }
                }
            });
        });
}

fn toasts(app: &mut App, ui: &egui::Ui) {
    if app.toasts.is_empty() {
        return;
    }
    let p = theme::pal(ui);
    let ctx = ui.ctx().clone();
    egui::Area::new(egui::Id::unique("toasts"))
        .order(egui::Order::Tooltip)
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -18.0))
        .interactable(false)
        .show(&ctx, |ui| {
            ui.set_max_width(520.0);
            for t in &app.toasts {
                egui::Frame::new()
                    .fill(if t.error { p.danger } else { p.accent })
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&t.text).color(Color32::WHITE));
                    });
                ui.add_space(4.0);
            }
        });
}

/// Applies what the user did on a card.
pub fn apply(app: &mut App, act: Act) {
    match act {
        Act::Thread(uri) => app.open_thread(&uri),
        Act::Profile(id) => app.open_profile(&id),
        Act::Like(uri) => app.toggle_like(&uri),
        Act::Repost(uri) => app.toggle_repost(&uri),
        Act::Reply(p) => app.open_reply(&p),
        Act::Quote(p) => app.open_quote(&p),
        Act::Images(v, i) => app.open_viewer(v, i),
        Act::Link(u) => app.open_url(&u),
        Act::Tag(t) => app.open_tag(&t),
        Act::CopyLink(u) => {
            app.ctx.copy_text(u);
            app.toast("Link copied.", false);
        }
        Act::CopyText(t) => {
            app.ctx.copy_text(t);
            app.toast("Text copied.", false);
        }
        Act::Reveal(uri) => {
            app.revealed.insert(uri);
        }
    }
}

/// What the footer of a paged list needs to know.
pub struct Footer<'a> {
    pub loading: bool,
    pub error: Option<&'a str>,
    pub loaded: bool,
    pub end: bool,
    pub count: usize,
    pub empty: &'a str,
}

/// Footer of a paged list: spinner, error with retry, end marker. Returns `(want_more, retry)`
/// where `want_more` is true when the end of the list is (nearly) on screen.
pub fn list_footer(ui: &mut egui::Ui, p: Palette, f: &Footer) -> (bool, bool) {
    let mut retry = false;
    if let Some(e) = f.error {
        ui.add_space(8.0);
        retry = widgets::error_box(ui, p, e, true);
    }
    let mut more = false;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    if f.loading {
        ui.put(
            egui::Rect::from_center_size(rect.center(), vec2(24.0, 24.0)),
            egui::Spinner::new(),
        );
    } else if f.loaded && f.count == 0 && f.error.is_none() {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            f.empty,
            egui::FontId::proportional(14.5),
            p.muted,
        );
    } else if f.end && f.count > 0 {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "You reached the end.",
            egui::FontId::proportional(13.0),
            p.muted,
        );
    } else if !f.end && f.error.is_none() && f.loaded {
        // Start the next page well before the user gets there.
        let near = ui.clip_rect().expand2(vec2(0.0, 900.0));
        more = near.intersects(rect);
    }
    (more, retry)
}
