//! Thread view: ancestors above, the focused post, replies below.

use egui::{RichText, ScrollArea, Stroke, Ui};

use super::post::{self, Opts};
use super::theme;
use super::{COLUMN, apply, widgets};
use crate::app::{App, Screen};
use crate::model::{Thread, ThreadEntry};

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = theme::pal(ui);
    // Take the data out so the cards can borrow the app mutably while drawing.
    let (thread, loading, error, uri) = match app.stack.last_mut() {
        Some(Screen::Thread(t)) => (t.thread.take(), t.loading, t.error.clone(), t.uri.clone()),
        _ => return,
    };
    let mut act = None;
    let mut retry = false;
    ScrollArea::vertical()
        .id_salt(("thread", &uri))
        .auto_shrink(false)
        .show(ui, |ui| {
            widgets::centered(ui, COLUMN, |ui| {
                if let Some(th) = &thread {
                    act = draw(app, ui, th, &uri);
                }
                if loading && thread.is_none() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| ui.spinner());
                }
                if let Some(e) = &error {
                    ui.add_space(10.0);
                    retry = widgets::error_box(ui, p, e, true);
                }
            });
        });
    if let Some(Screen::Thread(t)) = app.stack.last_mut() {
        t.thread = thread;
    }
    if retry {
        app.refresh();
    }
    if let Some(a) = act {
        apply(app, a);
    }
}

fn entry(
    app: &mut App,
    ui: &mut Ui,
    e: &ThreadEntry,
    salt: &str,
    indent: f32,
) -> Option<post::Act> {
    let p = theme::pal(ui);
    match e {
        ThreadEntry::Post(post) => {
            let o = Opts {
                indent,
                ..Opts::new(salt)
            };
            post::card(app, ui, post, &o)
        }
        ThreadEntry::Unavailable(why) => {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0 + indent);
                ui.label(RichText::new(why).color(p.muted));
            });
            ui.add_space(8.0);
            widgets::hline(ui, p);
            None
        }
    }
}

fn draw(app: &mut App, ui: &mut Ui, th: &Thread, uri: &str) -> Option<post::Act> {
    let p = theme::pal(ui);
    let mut act = None;
    let salt = format!("thread:{uri}");
    for a in &th.ancestors {
        if let Some(x) = entry(app, ui, a, &salt, 0.0) {
            act = Some(x);
        }
    }
    let focus = Opts {
        focus: true,
        ..Opts::new(&salt)
    };
    if let Some(x) = post::card(app, ui, &th.focus, &focus) {
        act = Some(x);
    }
    if th.replies.is_empty() {
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            widgets::muted(ui, p, "No replies yet.");
        });
        return act;
    }
    ui.add_space(6.0);
    ui.label(RichText::new("  Replies").strong().color(p.muted));
    ui.add_space(2.0);
    for r in &th.replies {
        let indent = (f32::from(r.depth.saturating_sub(1))).min(4.0) * 16.0;
        let start = ui.cursor().min;
        if let Some(x) = entry(app, ui, &r.entry, &salt, indent) {
            act = Some(x);
        }
        if indent > 0.0 {
            // A thin line marks nested replies.
            let end_y = ui.cursor().min.y;
            let x = start.x + 14.0 + indent - 8.0;
            ui.painter().line_segment(
                [egui::pos2(x, start.y + 6.0), egui::pos2(x, end_y - 6.0)],
                Stroke::new(2.0, p.line),
            );
        }
    }
    act
}
