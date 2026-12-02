//! Notifications list.

use egui::{CornerRadius, RichText, ScrollArea, Sense, Ui};

use super::theme::{self, Palette};
use super::{COLUMN, Footer, list_footer, widgets};
use crate::app::App;
use crate::model::{NotifKind, Notification};
use crate::time;

enum Go {
    Thread(String),
    Profile(String),
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = theme::pal(ui);
    if !app.signed_in() {
        widgets::centered(ui, COLUMN, |ui| {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                widgets::muted(ui, p, "Sign in to see your notifications.");
                ui.add_space(8.0);
                if ui.button("Sign in").clicked() {
                    app.start_add_account();
                }
            });
        });
        return;
    }
    let list = std::mem::take(&mut app.notifs.list);
    let mut go = None;
    let (mut more, mut retry) = (false, false);
    ScrollArea::vertical()
        .id_salt("notifications")
        .auto_shrink(false)
        .show(ui, |ui| {
            widgets::centered(ui, COLUMN, |ui| {
                ui.add_space(6.0);
                for n in &list.items {
                    if let Some(g) = row(app, ui, p, n) {
                        go = Some(g);
                    }
                }
                (more, retry) = list_footer(
                    ui,
                    p,
                    &Footer {
                        loading: list.loading,
                        error: list.error.as_deref(),
                        loaded: list.loaded,
                        end: list.end,
                        count: list.items.len(),
                        empty: "No notifications yet.",
                    },
                );
            });
        });
    app.notifs.list = list;
    if more {
        app.load_notifications(false);
    }
    if retry {
        let reset = app.notifs.list.items.is_empty();
        app.load_notifications(reset);
    }
    match go {
        Some(Go::Thread(u)) => app.open_thread(&u),
        Some(Go::Profile(id)) => app.open_profile(&id),
        None => {}
    }
}

fn kind_label(k: &NotifKind) -> &'static str {
    match k {
        NotifKind::Like => "Like",
        NotifKind::Repost => "Repost",
        NotifKind::Follow => "Follow",
        NotifKind::Mention => "Mention",
        NotifKind::Reply => "Reply",
        NotifKind::Quote => "Quote",
        NotifKind::Other(_) => "Other",
    }
}

fn kind_color(p: Palette, k: &NotifKind) -> egui::Color32 {
    match k {
        NotifKind::Like => p.like,
        NotifKind::Repost => p.repost,
        _ => p.accent,
    }
}

fn row(app: &mut App, ui: &mut Ui, p: Palette, n: &Notification) -> Option<Go> {
    let mut go = None;
    let out = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        let frame = egui::Frame::new()
            .fill(if n.read {
                egui::Color32::TRANSPARENT
            } else {
                p.accent.linear_multiply(0.10)
            })
            .inner_margin(egui::Margin::symmetric(14, 10));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let av = widgets::avatar(
                    ui,
                    &mut app.images,
                    n.author.avatar.as_deref(),
                    n.author.name(),
                    38.0,
                );
                if av.clicked() {
                    go = Some(Go::Profile(n.author.id.clone()));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(n.author.name()).strong().color(p.text));
                        ui.label(RichText::new(n.kind.verb()).color(p.text));
                        ui.label(
                            RichText::new(format!(
                                "\u{b7} {}",
                                time::relative(n.created_at, app.now)
                            ))
                            .color(p.muted),
                        );
                    });
                    if let Some(t) = n.preview.as_deref().filter(|t| !t.is_empty()) {
                        let short: String = t.chars().take(180).collect();
                        ui.label(RichText::new(short).color(p.muted));
                    }
                    egui::Frame::new()
                        .fill(kind_color(p, &n.kind).linear_multiply(0.16))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(6, 1))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(kind_label(&n.kind))
                                    .small()
                                    .color(kind_color(p, &n.kind)),
                            );
                        });
                });
            });
        });
    });
    if out.response.clicked() && go.is_none() {
        go = match (&n.kind, &n.subject_uri) {
            (NotifKind::Follow, _) | (_, None) => Some(Go::Profile(n.author.id.clone())),
            (_, Some(u)) => Some(Go::Thread(u.clone())),
        };
    }
    widgets::hline(ui, p);
    go
}
