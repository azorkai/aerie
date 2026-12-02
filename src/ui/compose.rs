//! The post composer: text, up to four pictures with alt text, reply / quote context.

use egui::{Key, RichText, TextEdit, Ui, vec2};

use super::theme::{self, Palette};
use crate::app::{App, Compose, PostContext};
use crate::richtext::{self, MAX_GRAPHEMES};

pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(mut c) = app.compose.take() else {
        return;
    };
    let p = theme::pal(ui);
    let ctx = ui.ctx().clone();
    let mut close = false;
    let mut submit = false;
    let mut pick = false;

    let width = (ctx.content_rect().width() - 40.0).clamp(280.0, 540.0);
    let modal = egui::Modal::new(egui::Id::unique("compose_modal")).show(&ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 8.0;
        let title = if c.reply.is_some() {
            "Reply"
        } else if c.quote.is_some() {
            "Quote post"
        } else {
            "New post"
        };
        ui.label(RichText::new(title).size(18.0).strong());

        if let Some((_, cx)) = &c.reply {
            context_box(ui, p, "Replying to", cx);
        }
        if let Some((_, cx)) = &c.quote {
            context_box(ui, p, "Quoting", cx);
        }

        let hint = if c.reply.is_some() {
            "Write your reply"
        } else {
            "What's up?"
        };
        let edit = TextEdit::multiline(&mut c.text)
            .hint_text(hint)
            .desired_rows(5)
            .desired_width(f32::INFINITY)
            .lock_focus(true);
        let out = ui.add_enabled(!c.posting, edit);
        if c.focus {
            out.request_focus();
            c.focus = false;
        }

        images(ui, p, &mut c);

        let used = richtext::grapheme_len(c.text.trim());
        let over = used > MAX_GRAPHEMES;
        let valid = !c.posting && c.preparing == 0 && !over && (used > 0 || !c.images.is_empty());
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!c.posting && c.images.len() + c.preparing < 4, |ui| {
                if ui.button("Add pictures").clicked() {
                    pick = true;
                }
            });
            ui.label(
                RichText::new(format!("{} / 4", c.images.len() + c.preparing))
                    .small()
                    .color(p.muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let post_btn = egui::Button::new(
                    RichText::new(if c.posting { "Posting..." } else { "Post" })
                        .strong()
                        .color(egui::Color32::WHITE),
                )
                .fill(if valid {
                    p.accent
                } else {
                    p.accent.linear_multiply(0.4)
                })
                .corner_radius(egui::CornerRadius::same(16))
                .min_size(vec2(80.0, 32.0));
                if ui.add_enabled(valid, post_btn).clicked() {
                    submit = true;
                }
                ui.add_enabled_ui(!c.posting, |ui| {
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                let left = MAX_GRAPHEMES as i64 - used as i64;
                ui.label(
                    RichText::new(left.to_string())
                        .color(if over {
                            p.danger
                        } else if left < 30 {
                            p.like
                        } else {
                            p.muted
                        })
                        .strong(),
                );
                if c.posting || c.preparing > 0 {
                    ui.spinner();
                }
            });
        });
        if let Some(e) = &c.error {
            ui.colored_label(p.danger, e);
        }
        ui.label(
            RichText::new("Ctrl+Enter posts. Drop picture files onto the window to attach them.")
                .small()
                .color(p.muted),
        );
        if valid && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter)) {
            submit = true;
        }
    });
    if modal.should_close() && !c.posting {
        close = true;
    }

    if close {
        return;
    }
    app.compose = Some(c);
    if pick {
        app.pick_images();
    }
    if submit {
        app.submit_compose();
    }
}

fn context_box(ui: &mut Ui, p: Palette, what: &str, cx: &PostContext) {
    egui::Frame::new()
        .fill(p.card_hover)
        .corner_radius(8)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(format!("{what} {}", cx.author.name()))
                    .small()
                    .color(p.muted),
            );
            let short: String = cx.text.chars().take(140).collect();
            if !short.is_empty() {
                ui.label(RichText::new(short).color(p.text));
            }
        });
}

fn images(ui: &mut Ui, p: Palette, c: &mut Compose) {
    if c.images.is_empty() {
        return;
    }
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        for (i, img) in c.images.iter_mut().enumerate() {
            ui.vertical(|ui| {
                ui.set_width(118.0);
                let (rect, _) = ui.allocate_exact_size(vec2(118.0, 90.0), egui::Sense::hover());
                match &img.thumb {
                    Some(t) => {
                        let [iw, ih] = t.resolution();
                        let scale = (118.0 / iw as f32).min(90.0 / ih as f32);
                        let r = egui::Rect::from_center_size(
                            rect.center(),
                            vec2(iw as f32 * scale, ih as f32 * scale),
                        );
                        ui.painter().image(
                            t.id(),
                            r,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    }
                    None => {
                        ui.painter().rect_filled(rect, 6, p.placeholder);
                    }
                }
                ui.add(
                    TextEdit::singleline(&mut img.alt)
                        .hint_text("Alt text")
                        .desired_width(118.0),
                );
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
    });
    if let Some(i) = remove {
        c.images.remove(i);
    }
    let missing = c.images.iter().filter(|i| i.alt.trim().is_empty()).count();
    if missing > 0 {
        ui.label(
            RichText::new("Alt text helps people who cannot see the picture.")
                .small()
                .color(p.muted),
        );
    }
}
