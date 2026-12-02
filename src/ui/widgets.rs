//! Small shared widgets: centered column, avatars, hand-drawn icons, placeholders.

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder, pos2, vec2};

use super::theme::{self, Palette};
use crate::images::ImageCache;

/// A column of at most `max_w` points, centered in the available width.
pub fn centered<R>(ui: &mut Ui, max_w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let avail = ui.available_width();
    let w = avail.min(max_w);
    let x = ui.cursor().min.x + (avail - w) / 2.0;
    let rect = Rect::from_min_size(pos2(x, ui.cursor().min.y), vec2(w, f32::INFINITY));
    let out = ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        ui.set_width(w);
        add(ui)
    });
    out.inner
}

/// Round avatar. A colored disc with the first letter stands in while the picture loads.
pub fn avatar(
    ui: &mut Ui,
    images: &mut ImageCache,
    url: Option<&str>,
    seed: &str,
    size: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let painter = ui.painter_at(rect);
    let loaded = url
        .filter(|u| !u.is_empty())
        .and_then(|u| images.get(u, (size * 3.0) as u32));
    match loaded {
        Some(img) => {
            let shape = egui::epaint::RectShape::filled(
                rect,
                CornerRadius::same((size / 2.0).round() as u8),
                Color32::WHITE,
            )
            .with_texture(
                img.texture.id(),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            );
            painter.add(shape);
        }
        None => {
            painter.circle_filled(rect.center(), size / 2.0, theme::name_color(seed));
            let letter = seed
                .trim_start_matches('@')
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                letter,
                egui::FontId::proportional(size * 0.45),
                Color32::WHITE,
            );
        }
    }
    resp
}

/// Draws a picture cropped to fill `rect` (like CSS `object-fit: cover`), with rounded corners.
pub fn cover_image(
    ui: &Ui,
    images: &mut ImageCache,
    url: &str,
    rect: Rect,
    radius: u8,
    max_side: u32,
    placeholder: Color32,
) {
    let painter = ui.painter_at(rect.expand(1.0));
    match images.get(url, max_side) {
        Some(img) => {
            let [iw, ih] = img.size;
            let (iw, ih) = (iw.max(1) as f32, ih.max(1) as f32);
            let target = rect.width() / rect.height().max(1.0);
            let src = iw / ih;
            // The part of the picture that stays visible, in 0..1 texture coordinates.
            let uv = if src > target {
                let keep = target / src;
                Rect::from_min_max(pos2((1.0 - keep) / 2.0, 0.0), pos2((1.0 + keep) / 2.0, 1.0))
            } else {
                let keep = src / target;
                Rect::from_min_max(pos2(0.0, (1.0 - keep) / 2.0), pos2(1.0, (1.0 + keep) / 2.0))
            };
            painter.add(
                egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE)
                    .with_texture(img.texture.id(), uv),
            );
        }
        None => {
            painter.rect_filled(rect, CornerRadius::same(radius), placeholder);
        }
    }
}

/// Picture scaled to fit inside `rect`, centered (no cropping).
pub fn fit_image(ui: &Ui, images: &mut ImageCache, url: &str, rect: Rect, max_side: u32) -> bool {
    match images.get(url, max_side) {
        Some(img) => {
            let [iw, ih] = img.size;
            let (iw, ih) = (iw.max(1) as f32, ih.max(1) as f32);
            let scale = (rect.width() / iw).min(rect.height() / ih);
            let size = vec2(iw * scale, ih * scale);
            let r = Rect::from_center_size(rect.center(), size);
            ui.painter().image(
                img.texture.id(),
                r,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            true
        }
        None => false,
    }
}

/// An error line with an optional retry button. Returns true when "Try again" was clicked.
pub fn error_box(ui: &mut Ui, p: Palette, message: &str, retry: bool) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(p.danger.linear_multiply(0.12))
        .stroke(Stroke::new(1.0, p.danger.linear_multiply(0.5)))
        .corner_radius(8)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(p.danger, message);
                if retry && ui.button("Try again").clicked() {
                    clicked = true;
                }
            });
        });
    clicked
}

pub fn muted(ui: &mut Ui, p: Palette, text: &str) {
    ui.label(egui::RichText::new(text).color(p.muted));
}

/// Separator line across the available width.
pub fn hline(ui: &mut Ui, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0, p.line),
    );
}

/// `12345` -> `12.3K`
pub fn compact_number(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}K", n as f64 / 1_000.0),
        10_000..=999_999 => format!("{}K", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

// ---- icons (drawn, so they do not depend on font glyphs) ---------------------------------------

pub fn heart(ui: &Ui, c: Pos2, size: f32, color: Color32, filled: bool) {
    let painter = ui.painter();
    if filled {
        let r = size * 0.27;
        painter.circle_filled(c + vec2(-r * 0.95, -r * 0.55), r, color);
        painter.circle_filled(c + vec2(r * 0.95, -r * 0.55), r, color);
        painter.add(Shape::convex_polygon(
            vec![
                c + vec2(-size * 0.5 + 0.2, -r * 0.2),
                c + vec2(size * 0.5 - 0.2, -r * 0.2),
                c + vec2(0.0, size * 0.48),
            ],
            color,
            Stroke::NONE,
        ));
    } else {
        // Classic parametric heart.
        let pts: Vec<Pos2> = (0..=48)
            .map(|i| {
                let t = i as f32 / 48.0 * std::f32::consts::TAU;
                let x = 16.0 * t.sin().powi(3);
                let y = 13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos();
                c + vec2(x, -y) * (size / 36.0)
            })
            .collect();
        painter.add(Shape::closed_line(pts, Stroke::new(1.6, color)));
    }
}

pub fn reply_icon(ui: &Ui, c: Pos2, size: f32, color: Color32) {
    let painter = ui.painter();
    let r = Rect::from_center_size(c - vec2(0.0, size * 0.05), vec2(size * 0.95, size * 0.7));
    painter.rect_stroke(
        r,
        CornerRadius::same(4),
        Stroke::new(1.6, color),
        egui::StrokeKind::Middle,
    );
    let tail = [
        pos2(r.left() + size * 0.18, r.bottom()),
        pos2(r.left() + size * 0.14, r.bottom() + size * 0.22),
        pos2(r.left() + size * 0.38, r.bottom()),
    ];
    painter.add(Shape::convex_polygon(tail.to_vec(), color, Stroke::NONE));
}

pub fn repost_icon(ui: &Ui, c: Pos2, size: f32, color: Color32) {
    let painter = ui.painter();
    let s = Stroke::new(1.6, color);
    let w = size * 0.5;
    let h = size * 0.28;
    // Upper arrow, pointing right.
    painter.line_segment([c + vec2(-w, -h), c + vec2(w, -h)], s);
    painter.add(Shape::convex_polygon(
        vec![
            c + vec2(w + 3.0, -h),
            c + vec2(w - 3.0, -h - 3.5),
            c + vec2(w - 3.0, -h + 3.5),
        ],
        color,
        Stroke::NONE,
    ));
    // Lower arrow, pointing left.
    painter.line_segment([c + vec2(-w, h), c + vec2(w, h)], s);
    painter.add(Shape::convex_polygon(
        vec![
            c + vec2(-w - 3.0, h),
            c + vec2(-w + 3.0, h - 3.5),
            c + vec2(-w + 3.0, h + 3.5),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn dots_icon(ui: &Ui, c: Pos2, size: f32, color: Color32) {
    for dx in [-1.0, 0.0, 1.0] {
        ui.painter()
            .circle_filled(c + vec2(dx * size * 0.3, 0.0), 1.6, color);
    }
}

pub fn play_icon(ui: &Ui, rect: Rect) {
    let c = rect.center();
    let painter = ui.painter();
    painter.circle_filled(c, 26.0, Color32::from_black_alpha(150));
    painter.add(Shape::convex_polygon(
        vec![
            c + vec2(-8.0, -12.0),
            c + vec2(-8.0, 12.0),
            c + vec2(13.0, 0.0),
        ],
        Color32::WHITE,
        Stroke::NONE,
    ));
}

#[cfg(test)]
mod tests {
    use super::compact_number;

    #[test]
    fn compact() {
        assert_eq!(compact_number(999), "999");
        assert_eq!(compact_number(1_234), "1.2K");
        assert_eq!(compact_number(12_345), "12K");
        assert_eq!(compact_number(2_500_000), "2.5M");
    }
}
