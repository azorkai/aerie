//! Profile page: banner, counts, follow button and the posts / replies / media tabs.

use egui::{CornerRadius, Rect, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, vec2};

use super::post::{self, Opts};
use super::rich;
use super::theme::{self, Palette};
use super::{COLUMN, Footer, apply, list_footer, widgets};
use crate::app::{App, Screen, filter_index};
use crate::model::{AuthorFilter, Profile};
use crate::richtext;

enum Pa {
    Follow(String),
    Filter(AuthorFilter),
    Open(String),
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = theme::pal(ui);
    let (profile, error, loading, filter, actor) = match app.stack.last_mut() {
        Some(Screen::Profile(v)) => (
            v.profile.take(),
            v.error.clone(),
            v.loading,
            v.filter,
            v.actor.clone(),
        ),
        _ => return,
    };
    let fi = filter_index(filter);
    let list = match app.stack.last_mut() {
        Some(Screen::Profile(v)) => std::mem::take(&mut v.lists[fi]),
        _ => return,
    };

    let mut act = None;
    let mut pa = None;
    let (mut more, mut retry) = (false, false);
    ScrollArea::vertical()
        .id_salt(("profile", &actor, fi))
        .auto_shrink(false)
        .show(ui, |ui| {
            widgets::centered(ui, COLUMN, |ui| {
                match &profile {
                    Some(pr) => pa = header(app, ui, p, pr, filter),
                    None if loading => {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| ui.spinner());
                    }
                    None => {}
                }
                if let Some(e) = &error {
                    ui.add_space(10.0);
                    if widgets::error_box(ui, p, e, true) {
                        app.refresh();
                    }
                }
                if profile.is_some() {
                    let salt = format!("profile:{actor}:{fi}");
                    for item in &list.items {
                        let o = Opts {
                            reason: item.reason.as_ref(),
                            reply_parent: item.reply_parent.as_ref(),
                            ..Opts::new(&salt)
                        };
                        if let Some(a) = post::card(app, ui, &item.post, &o) {
                            act = Some(a);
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
                            empty: "No posts here yet.",
                        },
                    );
                }
            });
        });

    if let Some(Screen::Profile(v)) = app.stack.last_mut() {
        v.profile = profile;
        v.lists[fi] = list;
    }
    match pa {
        Some(Pa::Follow(id)) => app.toggle_follow(&id),
        Some(Pa::Filter(f)) => app.set_profile_filter(f),
        Some(Pa::Open(u)) => app.open_url(&u),
        None => {}
    }
    if more || retry {
        let idx = app.stack.len() - 1;
        let reset = retry && fresh_failure(app);
        if reset {
            app.load_author(idx, filter, true);
        } else {
            app.load_more_author();
        }
    }
    if let Some(a) = act {
        apply(app, a);
    }
}

/// A retry after a failed first page starts over; after a failed later page it continues.
fn fresh_failure(app: &App) -> bool {
    match app.stack.last() {
        Some(Screen::Profile(v)) => v.lists[filter_index(v.filter)].items.is_empty(),
        _ => false,
    }
}

fn header(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    pr: &Profile,
    filter: AuthorFilter,
) -> Option<Pa> {
    let mut pa = None;
    let w = ui.available_width();
    let (banner, _) = ui.allocate_exact_size(vec2(w, 150.0), Sense::hover());
    match pr.banner.as_deref().filter(|b| !b.is_empty()) {
        Some(b) => widgets::cover_image(ui, &mut app.images, b, banner, 0, 1000, p.placeholder),
        None => {
            ui.painter().rect_filled(
                banner,
                CornerRadius::ZERO,
                theme::name_color(&pr.handle).linear_multiply(0.45),
            );
        }
    }
    // The avatar overlaps the banner's lower edge.
    let size = 84.0;
    let av = Rect::from_min_size(
        banner.left_bottom() + vec2(16.0, -size / 2.0),
        vec2(size, size),
    );
    ui.painter()
        .circle_filled(av.center(), size / 2.0 + 4.0, p.card);
    ui.scope_builder(UiBuilder::new().max_rect(av), |ui| {
        widgets::avatar(ui, &mut app.images, pr.avatar.as_deref(), pr.name(), size);
    });

    let own = app.account.as_ref().is_some_and(|a| a.id == pr.id);
    ui.allocate_ui_with_layout(
        vec2(w, size / 2.0 + 6.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.add_space(12.0);
            if let Some(u) = app.backend.profile_url(&pr.handle)
                && ui.button("Open in browser").clicked()
            {
                pa = Some(Pa::Open(u));
            }
            if !own {
                let following = pr.following.is_some();
                let label = if following { "Following" } else { "Follow" };
                let mut b = egui::Button::new(RichText::new(label).strong().color(if following {
                    p.text
                } else {
                    egui::Color32::WHITE
                }))
                .corner_radius(CornerRadius::same(16))
                .min_size(vec2(96.0, 32.0));
                if !following {
                    b = b.fill(p.accent);
                }
                if ui.add(b).clicked() {
                    pa = Some(Pa::Follow(pr.id.clone()));
                }
            }
        },
    );

    ui.indent("profile_info", |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(pr.name()).size(22.0).strong().color(p.text));
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("@{}", pr.handle)).color(p.muted));
            if pr.followed_by && !own {
                egui::Frame::new()
                    .fill(p.card_hover)
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(6, 1))
                    .show(ui, |ui| {
                        ui.label(RichText::new("Follows you").small().color(p.muted));
                    });
            }
        });
        if !pr.description.trim().is_empty() {
            ui.add_space(4.0);
            let facets = richtext::build_facets(&pr.description, &mut |h| Some(h.to_string()));
            if let Some(c) = rich::show(ui, &pr.description, &facets, 15.0, p.text, p.accent, None)
            {
                match c {
                    rich::Click::Mention(h) => app.open_profile(&h),
                    rich::Click::Link(u) => app.open_url(&u),
                    rich::Click::Tag(t) => app.open_tag(&t),
                }
            }
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "{} followers   {} following   {} posts",
                widgets::compact_number(pr.followers as u64),
                widgets::compact_number(pr.follows as u64),
                widgets::compact_number(pr.posts as u64)
            ))
            .color(p.muted),
        );
    });
    ui.add_space(8.0);

    // Tabs.
    ui.horizontal(|ui| {
        for (f, name) in [
            (AuthorFilter::Posts, "Posts"),
            (AuthorFilter::Replies, "Replies"),
            (AuthorFilter::Media, "Media"),
        ] {
            let active = f == filter;
            let galley = ui.painter().layout_no_wrap(
                name.to_string(),
                egui::FontId::proportional(15.0),
                if active { p.text } else { p.muted },
            );
            let (rect, resp) =
                ui.allocate_exact_size(vec2(galley.size().x + 28.0, 34.0), Sense::click());
            ui.painter().galley(
                rect.center() - galley.size() / 2.0,
                galley,
                if active { p.text } else { p.muted },
            );
            if active {
                ui.painter().line_segment(
                    [
                        rect.left_bottom() + vec2(12.0, -1.0),
                        rect.right_bottom() + vec2(-12.0, -1.0),
                    ],
                    Stroke::new(3.0, p.accent),
                );
            }
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                pa = Some(Pa::Filter(f));
            }
        }
    });
    widgets::hline(ui, p);
    pa
}
