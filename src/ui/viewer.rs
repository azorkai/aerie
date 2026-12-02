//! Full-screen image viewer.

use egui::{Align2, Color32, FontId, Key, Rect, Sense, Ui, vec2};

use crate::app::App;

pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(v) = app.viewer.as_ref() else {
        return;
    };
    let count = v.images.len();
    let mut index = v.index.min(count.saturating_sub(1));
    let ctx = ui.ctx().clone();
    let mut close = false;

    if count > 1 {
        let (left, right) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
            )
        });
        if left && index > 0 {
            index -= 1;
        }
        if right && index + 1 < count {
            index += 1;
        }
    }
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        close = true;
    }

    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("image_viewer"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(&ctx, |ui| {
            let (rect, bg) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, 0, Color32::from_black_alpha(235));
            let Some(img) = app
                .viewer
                .as_ref()
                .and_then(|v| v.images.get(index))
                .cloned()
            else {
                close = true;
                return;
            };
            let has_alt = !img.alt.trim().is_empty();
            let bottom = if has_alt { 74.0 } else { 40.0 };
            let area =
                Rect::from_min_max(rect.min + vec2(56.0, 16.0), rect.max - vec2(56.0, bottom));
            // The small version shows at once while the big one loads.
            let full_ready =
                crate::ui::widgets::fit_image(ui, &mut app.images, &img.full, area, 2400);
            if !full_ready {
                crate::ui::widgets::fit_image(ui, &mut app.images, &img.thumb, area, 1000);
                ui.put(
                    Rect::from_center_size(rect.center(), vec2(28.0, 28.0)),
                    egui::Spinner::new().color(Color32::WHITE),
                );
            }

            if has_alt {
                let text = ui.painter().layout(
                    img.alt.clone(),
                    FontId::proportional(14.0),
                    Color32::from_gray(225),
                    rect.width().min(760.0) - 32.0,
                );
                let pos = egui::pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - 66.0);
                ui.painter().galley(pos, text, Color32::from_gray(225));
            }
            if count > 1 {
                ui.painter().text(
                    rect.center_bottom() - vec2(0.0, 22.0),
                    Align2::CENTER_CENTER,
                    format!("{} / {}", index + 1, count),
                    FontId::proportional(14.0),
                    Color32::from_gray(200),
                );
                for (dir, label) in [(-1_i64, "\u{2039}"), (1, "\u{203a}")] {
                    let target = index as i64 + dir;
                    if target < 0 || target >= count as i64 {
                        continue;
                    }
                    let x = if dir < 0 {
                        rect.left() + 28.0
                    } else {
                        rect.right() - 28.0
                    };
                    let r =
                        Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(44.0, 64.0));
                    let resp =
                        ui.interact(r, egui::Id::unique(("viewer_nav", dir)), Sense::click());
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(42.0),
                        if resp.hovered() {
                            Color32::WHITE
                        } else {
                            Color32::from_gray(170)
                        },
                    );
                    if resp.clicked() {
                        index = target as usize;
                    }
                }
            }
            let x_rect =
                Rect::from_center_size(rect.right_top() + vec2(-30.0, 30.0), vec2(40.0, 40.0));
            let xr = ui.interact(x_rect, egui::Id::unique("viewer_close"), Sense::click());
            ui.painter().text(
                x_rect.center(),
                Align2::CENTER_CENTER,
                "\u{2715}",
                FontId::proportional(22.0),
                if xr.hovered() {
                    Color32::WHITE
                } else {
                    Color32::from_gray(180)
                },
            );
            if xr.clicked()
                || bg.clicked() && !area.contains(bg.interact_pointer_pos().unwrap_or_default())
            {
                close = true;
            }
        });

    if close {
        app.viewer = None;
    } else if let Some(v) = app.viewer.as_mut() {
        v.index = index;
    }
}
