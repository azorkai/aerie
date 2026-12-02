//! The post card: header, rich text, embeds and the action row.

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Color32, CornerRadius, FontId, Frame, Label, Margin, Rect, RichText, Sense, Shape, Stroke, Ui,
    UiBuilder, pos2, vec2,
};

use super::rich::{self, Click};
use super::theme::{self, Palette};
use super::widgets;
use crate::app::App;
use crate::model::{
    Author, Embed, ExternalCard, Image, Post, Quote, QuotedPost, Reason, VideoEmbed, warning_for,
};
use crate::time;

const AVATAR: f32 = 42.0;
const MAX_MEDIA_W: f32 = 520.0;

/// Something the user did on a card. Applied after drawing, see [`super::apply`].
#[derive(Debug, Clone)]
pub enum Act {
    Thread(String),
    Profile(String),
    Like(String),
    Repost(String),
    Reply(Box<Post>),
    Quote(Box<Post>),
    Images(Vec<Image>, usize),
    Link(String),
    Tag(String),
    CopyLink(String),
    CopyText(String),
    Reveal(String),
}

pub struct Opts<'a> {
    /// Prefix of the height-cache key (and widget ids): one per list.
    pub salt: &'a str,
    pub reason: Option<&'a Reason>,
    pub reply_parent: Option<&'a Author>,
    /// The main post of a thread view: bigger, not clickable, with exact time and stats.
    pub focus: bool,
    pub indent: f32,
}

impl<'a> Opts<'a> {
    pub fn new(salt: &'a str) -> Self {
        Self {
            salt,
            reason: None,
            reply_parent: None,
            focus: false,
            indent: 0.0,
        }
    }
}

fn from_click(c: Click) -> Act {
    match c {
        Click::Mention(id) => Act::Profile(id),
        Click::Link(u) => Act::Link(u),
        Click::Tag(t) => Act::Tag(t),
    }
}

pub fn card(app: &mut App, ui: &mut Ui, post: &Post, o: &Opts) -> Option<Act> {
    let p = theme::pal(ui);
    let width = ui.available_width();
    let reason_key = match o.reason {
        Some(Reason::Repost(by)) => by.id.as_str(),
        Some(Reason::Pinned) => "pin",
        None => "",
    };
    let key = format!("{}|{}|{}", o.salt, post.uri, reason_key);

    // Cards far outside the window are not laid out again: reserve their last known height.
    if !o.focus
        && let Some(&(w, h)) = app.heights.get(&key)
        && (w - width).abs() < 0.5
    {
        let r = Rect::from_min_size(ui.cursor().min, vec2(width, h));
        if !ui.is_rect_visible(r) {
            ui.allocate_space(vec2(width, h));
            return None;
        }
    }

    let mut act: Option<Act> = None;
    let bg = ui.painter().add(Shape::Noop);
    let sense = if o.focus {
        Sense::hover()
    } else {
        Sense::click()
    };
    let out = ui.scope_builder(UiBuilder::new().sense(sense), |ui| {
        Frame::new()
            .inner_margin(Margin {
                left: (14.0 + o.indent) as i8,
                right: 14,
                top: 10,
                bottom: 6,
            })
            .show(ui, |ui| {
                ui.set_width(width - 28.0 - o.indent);
                body(app, ui, p, post, o, &key, &mut act);
            });
    });
    let resp = out.response;
    if resp.hovered() && !o.focus {
        ui.painter().set(
            bg,
            Shape::rect_filled(resp.rect, CornerRadius::ZERO, p.card_hover),
        );
    }
    if act.is_none() && resp.clicked() && !o.focus {
        act = Some(Act::Thread(post.uri.clone()));
    }
    app.heights.insert(key, (width, resp.rect.height()));
    widgets::hline(ui, p);
    act
}

fn body(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    post: &Post,
    o: &Opts,
    key: &str,
    act: &mut Option<Act>,
) {
    match o.reason {
        Some(Reason::Repost(by)) => {
            ui.horizontal(|ui| {
                ui.add_space(AVATAR - 18.0);
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 14.0), Sense::hover());
                widgets::repost_icon(ui, r.center(), 14.0, p.muted);
                ui.label(
                    RichText::new(format!("Reposted by {}", by.name()))
                        .small()
                        .color(p.muted),
                );
            });
        }
        Some(Reason::Pinned) => {
            ui.horizontal(|ui| {
                ui.add_space(AVATAR - 18.0);
                ui.label(RichText::new("Pinned post").small().color(p.muted));
            });
        }
        None => {}
    }

    ui.horizontal_top(|ui| {
        let av = widgets::avatar(
            ui,
            &mut app.images,
            post.author.avatar.as_deref(),
            post.author.name(),
            AVATAR,
        );
        if av.clicked() {
            *act = Some(Act::Profile(post.author.id.clone()));
        }
        av.on_hover_cursor(egui::CursorIcon::PointingHand);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            header(app, ui, p, post, o, key, act);
            if let Some(a) = o.reply_parent {
                ui.label(
                    RichText::new(format!("Replying to @{}", a.handle))
                        .small()
                        .color(p.muted),
                );
            }
            content(app, ui, p, post, o, key, act);
            if o.focus {
                focus_footer(ui, p, post);
            }
            actions(app, ui, p, post, key, act);
        });
    });
}

fn header(
    app: &App,
    ui: &mut Ui,
    p: Palette,
    post: &Post,
    o: &Opts,
    key: &str,
    act: &mut Option<Act>,
) {
    let mut job = LayoutJob::default();
    job.append(
        post.author.name(),
        0.0,
        TextFormat {
            font_id: FontId::proportional(15.5),
            color: p.text,
            ..Default::default()
        },
    );
    let mut rest = format!("  @{}", post.author.handle);
    if !o.focus {
        rest.push_str(&format!(
            "  \u{b7}  {}",
            time::relative(post.created_at, app.now)
        ));
    }
    job.append(
        &rest,
        0.0,
        TextFormat {
            font_id: FontId::proportional(13.5),
            color: p.muted,
            ..Default::default()
        },
    );
    job.wrap = TextWrapping {
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('\u{2026}'),
        max_width: ui.available_width(),
    };
    let resp = ui
        .push_id(("hdr", key), |ui| {
            ui.add(Label::new(job).selectable(false).sense(Sense::click()))
        })
        .inner;
    if resp.clicked() {
        *act = Some(Act::Profile(post.author.id.clone()));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(time::full(post.created_at));
}

fn content(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    post: &Post,
    o: &Opts,
    key: &str,
    act: &mut Option<Act>,
) {
    if let Some(w) = post.content_warning()
        && !app.cfg.settings.show_sensitive
        && !app.revealed.contains(&post.uri)
    {
        Frame::new()
            .fill(p.placeholder)
            .corner_radius(8)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(w).color(p.muted));
                    if ui.button("Show anyway").clicked() {
                        *act = Some(Act::Reveal(post.uri.clone()));
                    }
                });
            });
        return;
    }
    let size = if o.focus { 17.5 } else { 15.0 };
    if let Some(c) = rich::show(ui, &post.text, &post.facets, size, p.text, p.accent, None) {
        *act = Some(from_click(c));
    }
    embed(app, ui, p, &post.embed, post, key, act);
}

fn focus_footer(ui: &mut Ui, p: Palette, post: &Post) {
    ui.add_space(4.0);
    ui.label(
        RichText::new(time::full(post.created_at))
            .small()
            .color(p.muted),
    );
    let mut parts = Vec::new();
    if post.repost_count > 0 {
        parts.push(format!("{} reposts", post.repost_count));
    }
    if post.quote_count > 0 {
        parts.push(format!("{} quotes", post.quote_count));
    }
    if post.like_count > 0 {
        parts.push(format!("{} likes", post.like_count));
    }
    if !parts.is_empty() {
        ui.label(RichText::new(parts.join("  \u{b7}  ")).color(p.muted));
    }
    ui.add_space(2.0);
}

// ---- embeds ------------------------------------------------------------------------------------

fn embed(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    e: &Embed,
    post: &Post,
    key: &str,
    act: &mut Option<Act>,
) {
    match e {
        Embed::None => {}
        Embed::Images(imgs) => images(app, ui, p, imgs, key, act),
        Embed::External(c) => external(app, ui, p, c, key, act),
        Embed::Video(v) => video(app, ui, p, v, post, key, act),
        Embed::Quote(q) => quote(app, ui, p, q, key, act),
        Embed::QuoteWithMedia(q, media) => {
            embed(app, ui, p, media, post, key, act);
            quote(app, ui, p, q, key, act);
        }
    }
}

fn images(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    imgs: &[Image],
    key: &str,
    act: &mut Option<Act>,
) {
    if imgs.is_empty() {
        return;
    }
    let w = ui.available_width().min(MAX_MEDIA_W);
    let gap = 4.0;
    let (cols, tile_h) = match imgs.len() {
        1 => {
            let (iw, ih) = imgs[0].aspect.unwrap_or((4, 3));
            let ratio = iw.max(1) as f32 / ih.max(1) as f32;
            (1, (w / ratio).clamp(120.0, 480.0))
        }
        2 => (2, 220.0),
        3 => (3, 170.0),
        _ => (2, 130.0),
    };
    let tile_w = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let rows = imgs.len().div_ceil(cols);
    for r in 0..rows {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for c in 0..cols {
                let i = r * cols + c;
                let Some(img) = imgs.get(i) else { break };
                let (rect, resp) = ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::click());
                widgets::cover_image(ui, &mut app.images, &img.thumb, rect, 8, 900, p.placeholder);
                if !img.alt.is_empty() {
                    alt_chip(ui, rect);
                }
                if resp.clicked() {
                    *act = Some(Act::Images(imgs.to_vec(), i));
                }
                let _ = key;
                resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        });
    }
}

fn alt_chip(ui: &Ui, rect: Rect) {
    let r = Rect::from_min_size(
        pos2(rect.left() + 6.0, rect.bottom() - 22.0),
        vec2(30.0, 16.0),
    );
    ui.painter()
        .rect_filled(r, CornerRadius::same(4), Color32::from_black_alpha(170));
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        "ALT",
        FontId::proportional(10.5),
        Color32::WHITE,
    );
}

fn external(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    c: &ExternalCard,
    key: &str,
    act: &mut Option<Act>,
) {
    let w = ui.available_width().min(MAX_MEDIA_W);
    let out = Frame::new()
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_width(w - 2.0);
            if let Some(t) = c.thumb.as_deref().filter(|t| !t.is_empty()) {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(w - 2.0, (w - 2.0) * 0.5), Sense::hover());
                widgets::cover_image(ui, &mut app.images, t, rect, 9, 800, p.placeholder);
            }
            Frame::new().inner_margin(10).show(ui, |ui| {
                ui.set_width(w - 22.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                if !c.title.is_empty() {
                    ui.add(Label::new(RichText::new(&c.title).size(15.0).color(p.text)).truncate());
                }
                if !c.description.is_empty() {
                    let mut job = LayoutJob::single_section(
                        c.description.clone(),
                        TextFormat {
                            font_id: FontId::proportional(13.0),
                            color: p.muted,
                            ..Default::default()
                        },
                    );
                    job.wrap = TextWrapping {
                        max_rows: 2,
                        break_anywhere: false,
                        overflow_character: Some('\u{2026}'),
                        max_width: ui.available_width(),
                    };
                    ui.label(job);
                }
                ui.label(RichText::new(domain(&c.uri)).small().color(p.muted));
            });
        });
    let resp = ui.interact(
        out.response.rect,
        ui.scope_id().with((key, "external")),
        Sense::click(),
    );
    if resp.clicked() {
        *act = Some(Act::Link(c.uri.clone()));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(&c.uri);
}

/// `https://www.example.com/a/b` -> `example.com`
pub fn domain(uri: &str) -> String {
    let rest = uri.split("://").nth(1).unwrap_or(uri);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.trim_start_matches("www.").to_string()
}

fn video(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    v: &VideoEmbed,
    post: &Post,
    key: &str,
    act: &mut Option<Act>,
) {
    let w = ui.available_width().min(MAX_MEDIA_W);
    let (vw, vh) = v.aspect.unwrap_or((16, 9));
    let h = (w * vh.max(1) as f32 / vw.max(1) as f32).clamp(140.0, 420.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    match v.thumbnail.as_deref().filter(|t| !t.is_empty()) {
        Some(t) => widgets::cover_image(ui, &mut app.images, t, rect, 8, 900, p.placeholder),
        None => {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), p.placeholder);
        }
    }
    widgets::play_icon(ui, rect);
    let _ = key;
    let hint = app.backend.post_url(post);
    if resp.clicked()
        && let Some(u) = &hint
    {
        *act = Some(Act::Link(u.clone()));
    }
    let tip = if hint.is_some() {
        "Video: opens the post in your browser"
    } else {
        "Video"
    };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip);
}

fn quote(app: &mut App, ui: &mut Ui, p: Palette, q: &Quote, key: &str, act: &mut Option<Act>) {
    let w = ui.available_width().min(MAX_MEDIA_W);
    match q {
        Quote::Post(qp) => quoted_post(app, ui, p, qp, w, key, act),
        Quote::Unavailable(why) | Quote::Other(why) => {
            Frame::new()
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(10)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.set_width(w - 22.0);
                    ui.label(RichText::new(why).color(p.muted));
                });
        }
    }
}

fn quoted_post(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    q: &QuotedPost,
    w: f32,
    key: &str,
    act: &mut Option<Act>,
) {
    let out = Frame::new()
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(10)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(w - 22.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                widgets::avatar(
                    ui,
                    &mut app.images,
                    q.author.avatar.as_deref(),
                    q.author.name(),
                    20.0,
                );
                let mut job = LayoutJob::default();
                job.append(
                    q.author.name(),
                    0.0,
                    TextFormat {
                        font_id: FontId::proportional(14.0),
                        color: p.text,
                        ..Default::default()
                    },
                );
                job.append(
                    &format!(
                        "  @{}  \u{b7}  {}",
                        q.author.handle,
                        time::relative(q.created_at, app.now)
                    ),
                    0.0,
                    TextFormat {
                        font_id: FontId::proportional(13.0),
                        color: p.muted,
                        ..Default::default()
                    },
                );
                job.wrap = TextWrapping {
                    max_rows: 1,
                    break_anywhere: true,
                    overflow_character: Some('\u{2026}'),
                    max_width: ui.available_width(),
                };
                ui.label(job);
            });
            if let Some(why) = warning_for(&q.labels)
                && !app.cfg.settings.show_sensitive
            {
                ui.label(RichText::new(format!("{why}: open the post to view it")).color(p.muted));
                return;
            }
            // Links inside a quoted post are not clickable here: the whole box opens the post.
            rich::show(ui, &q.text, &[], 14.0, p.text, p.text, Some(280));
            if let Some(img) = q.media.first() {
                let width = ui.available_width().min(260.0);
                let (rect, _) = ui.allocate_exact_size(vec2(width, 110.0), Sense::hover());
                widgets::cover_image(ui, &mut app.images, &img.thumb, rect, 6, 500, p.placeholder);
                if q.media.len() > 1 {
                    ui.label(
                        RichText::new(format!("+{} more", q.media.len() - 1))
                            .small()
                            .color(p.muted),
                    );
                }
            }
        });
    let resp = ui.interact(
        out.response.rect,
        ui.scope_id().with((key, "quote")),
        Sense::click(),
    );
    if resp.clicked() {
        *act = Some(Act::Thread(q.uri.clone()));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
}

// ---- actions -----------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Icon {
    Reply,
    Repost,
    Like,
    More,
}

fn action_button(
    ui: &mut Ui,
    p: Palette,
    icon: Icon,
    count: u32,
    active: Option<Color32>,
) -> egui::Response {
    let label = if count > 0 {
        widgets::compact_number(count as u64)
    } else {
        String::new()
    };
    let w = if matches!(icon, Icon::More) {
        36.0
    } else {
        64.0
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let hovered = resp.hovered();
    let base = active.unwrap_or(if hovered { p.text } else { p.muted });
    if hovered {
        ui.painter().rect_filled(
            rect.shrink2(vec2(2.0, 1.0)),
            CornerRadius::same(13),
            p.line.linear_multiply(0.45),
        );
    }
    let c = pos2(rect.left() + 16.0, rect.center().y);
    match icon {
        Icon::Reply => widgets::reply_icon(ui, c, 15.0, base),
        Icon::Repost => widgets::repost_icon(ui, c, 17.0, base),
        Icon::Like => widgets::heart(ui, c, 15.0, base, active.is_some()),
        Icon::More => widgets::dots_icon(ui, pos2(rect.center().x, c.y), 16.0, base),
    }
    if !label.is_empty() {
        ui.painter().text(
            pos2(rect.left() + 29.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.0),
            base,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn actions(app: &mut App, ui: &mut Ui, p: Palette, post: &Post, key: &str, act: &mut Option<Act>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let reply = action_button(ui, p, Icon::Reply, post.reply_count, None);
        if reply.clicked() {
            *act = Some(Act::Reply(Box::new(post.clone())));
        }

        let rp = action_button(
            ui,
            p,
            Icon::Repost,
            post.repost_count,
            post.reposted().then_some(p.repost),
        );
        egui::Popup::menu(&rp)
            .id(ui.scope_id().with((key, "repost")))
            .show(|ui| {
                let label = if post.reposted() {
                    "Undo repost"
                } else {
                    "Repost"
                };
                if ui.button(label).clicked() {
                    *act = Some(Act::Repost(post.uri.clone()));
                }
                if ui.button("Quote post").clicked() {
                    *act = Some(Act::Quote(Box::new(post.clone())));
                }
            });

        let like = action_button(
            ui,
            p,
            Icon::Like,
            post.like_count,
            post.liked().then_some(p.like),
        );
        if like.clicked() {
            *act = Some(Act::Like(post.uri.clone()));
        }

        let more = action_button(ui, p, Icon::More, 0, None);
        let url = app.backend.post_url(post);
        egui::Popup::menu(&more)
            .id(ui.scope_id().with((key, "more")))
            .show(|ui| {
                if let Some(u) = &url {
                    if ui.button("Copy link to post").clicked() {
                        *act = Some(Act::CopyLink(u.clone()));
                    }
                    if ui.button("Open in browser").clicked() {
                        *act = Some(Act::Link(u.clone()));
                    }
                }
                if !post.text.is_empty() && ui.button("Copy text").clicked() {
                    *act = Some(Act::CopyText(post.text.clone()));
                }
                if ui.button("Open author profile").clicked() {
                    *act = Some(Act::Profile(post.author.id.clone()));
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::domain;

    #[test]
    fn domains() {
        assert_eq!(domain("https://www.example.com/a?b#c"), "example.com");
        assert_eq!(domain("http://sub.example.org"), "sub.example.org");
        assert_eq!(domain("example.net/x"), "example.net");
    }
}
