//! Home: feed tabs and the infinite post list.

use egui::{RichText, ScrollArea, Sense, Stroke, Ui, vec2};

use super::post::{self, Opts};
use super::theme::{self, Palette};
use super::{COLUMN, Footer, apply, list_footer, widgets};
use crate::app::App;

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = theme::pal(ui);
    widgets::centered(ui, COLUMN, |ui| tabs(app, ui, p));

    let Some(feed) = app.home.active_feed().cloned() else {
        widgets::centered(ui, COLUMN, |ui| {
            ui.add_space(20.0);
            if let Some(e) = app.home.feeds_error.clone() {
                if widgets::error_box(ui, p, &e, true) {
                    app.load_feeds();
                }
            } else {
                ui.vertical_centered(|ui| ui.spinner());
            }
        });
        return;
    };
    let id = feed.id();
    let mut col = app.home.columns.remove(&id).unwrap_or_default();

    // "N new posts" strip from the periodic check.
    let mut show_new = false;
    if let Some(n) = col.new_count {
        widgets::centered(ui, COLUMN, |ui| {
            let label = if col.new_more {
                format!("{n}+ new posts")
            } else if n == 1 {
                "1 new post".to_string()
            } else {
                format!("{n} new posts")
            };
            let btn = egui::Button::new(
                RichText::new(format!("\u{2191}  {label}"))
                    .strong()
                    .color(egui::Color32::WHITE),
            )
            .fill(p.accent)
            .min_size(vec2(ui.available_width(), 30.0));
            show_new = ui.add(btn).clicked();
        });
    }

    let mut act = None;
    let (mut more, mut retry) = (false, false);
    let mut area = ScrollArea::vertical()
        .id_salt(("feed", &id))
        .auto_shrink(false);
    if col.scroll_top {
        area = area.vertical_scroll_offset(0.0);
        col.scroll_top = false;
    }
    area.show(ui, |ui| {
        widgets::centered(ui, COLUMN, |ui| {
            for item in &col.list.items {
                let o = Opts {
                    reason: item.reason.as_ref(),
                    reply_parent: item.reply_parent.as_ref(),
                    ..Opts::new(&id)
                };
                if let Some(a) = post::card(app, ui, &item.post, &o) {
                    act = Some(a);
                }
            }
            let empty = if app.signed_in() {
                "Nothing here yet."
            } else {
                "Nothing to show."
            };
            (more, retry) = list_footer(
                ui,
                p,
                &Footer {
                    loading: col.list.loading,
                    error: col.list.error.as_deref(),
                    loaded: col.list.loaded,
                    end: col.list.end,
                    count: col.list.items.len(),
                    empty,
                },
            );
        });
    });
    app.home.columns.insert(id.clone(), col);

    if show_new {
        app.show_new_posts();
    }
    if more {
        app.load_feed(&id, false);
    }
    if retry {
        let reload = app
            .home
            .columns
            .get(&id)
            .is_some_and(|c| c.list.items.is_empty());
        app.load_feed(&id, reload);
    }
    if let Some(a) = act {
        apply(app, a);
    }
}

fn tabs(app: &mut App, ui: &mut Ui, p: Palette) {
    ui.add_space(6.0);
    let mut select = None;
    let mut refresh = false;
    ui.horizontal(|ui| {
        ScrollArea::horizontal()
            .id_salt("feed_tabs")
            .max_width((ui.available_width() - 84.0).max(120.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, f) in app.home.feeds.iter().enumerate() {
                        let active = i == app.home.active;
                        let galley = ui.painter().layout_no_wrap(
                            f.title.clone(),
                            egui::FontId::proportional(15.0),
                            if active { p.text } else { p.muted },
                        );
                        let size = vec2(galley.size().x + 22.0, 32.0);
                        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                        if resp.hovered() && !active {
                            ui.painter().rect_filled(rect, 8, p.card_hover);
                        }
                        ui.painter().galley(
                            rect.center() - galley.size() / 2.0,
                            galley,
                            if active { p.text } else { p.muted },
                        );
                        if active {
                            ui.painter().line_segment(
                                [
                                    rect.left_bottom() + vec2(10.0, -1.0),
                                    rect.right_bottom() + vec2(-10.0, -1.0),
                                ],
                                Stroke::new(3.0, p.accent),
                            );
                        }
                        if resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            select = Some(i);
                        }
                    }
                });
            });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Refresh").clicked() {
                refresh = true;
            }
        });
    });
    if !app.signed_in() {
        ui.label(
            RichText::new("Showing the public Discover feed. Sign in to see your own feeds.")
                .small()
                .color(p.muted),
        );
    }
    ui.add_space(2.0);
    widgets::hline(ui, p);
    if let Some(i) = select {
        app.select_feed(i);
    }
    if refresh {
        app.refresh();
    }
}
