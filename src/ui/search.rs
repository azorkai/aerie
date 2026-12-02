//! Search: people and posts.

use egui::{RichText, ScrollArea, Sense, Ui, vec2};

use super::post::{self, Opts};
use super::theme::{self, Palette};
use super::{COLUMN, Footer, apply, list_footer, widgets};
use crate::app::{App, SearchMode};
use crate::model::Profile;

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = theme::pal(ui);
    let mut submit = false;
    let mut mode = None;
    widgets::centered(ui, COLUMN, |ui| {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let edit = egui::TextEdit::singleline(&mut app.search.input)
                .hint_text("Search people and posts")
                .desired_width(ui.available_width() - 100.0);
            let resp = ui.add(edit);
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if ui.button("Search").clicked() {
                submit = true;
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            for (m, name) in [(SearchMode::People, "People"), (SearchMode::Posts, "Posts")] {
                if ui
                    .selectable_label(app.search.mode == m, RichText::new(name).size(15.0))
                    .clicked()
                {
                    mode = Some(m);
                }
            }
        });
        ui.add_space(4.0);
        widgets::hline(ui, p);
    });
    if submit {
        app.submit_search();
    }
    if let Some(m) = mode {
        app.set_search_mode(m);
    }

    if app.search.query.is_empty() {
        widgets::centered(ui, COLUMN, |ui| {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                widgets::muted(ui, p, "Type a name, handle or words to search for.");
            });
        });
        return;
    }
    match app.search.mode {
        SearchMode::People => people(app, ui, p),
        SearchMode::Posts => posts(app, ui, p),
    }
}

fn people(app: &mut App, ui: &mut Ui, p: Palette) {
    let list = std::mem::take(&mut app.search.people);
    let mut follow = None;
    let mut open = None;
    let (mut more, mut retry) = (false, false);
    ScrollArea::vertical()
        .id_salt("search_people")
        .auto_shrink(false)
        .show(ui, |ui| {
            widgets::centered(ui, COLUMN, |ui| {
                for pr in &list.items {
                    person_row(app, ui, p, pr, &mut follow, &mut open);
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
                        empty: "No people found.",
                    },
                );
            });
        });
    app.search.people = list;
    if let Some(id) = follow {
        app.toggle_follow(&id);
    }
    if let Some(id) = open {
        app.open_profile(&id);
    }
    if more {
        app.load_people(false);
    }
    if retry {
        let reset = app.search.people.items.is_empty();
        app.load_people(reset);
    }
}

fn person_row(
    app: &mut App,
    ui: &mut Ui,
    p: Palette,
    pr: &Profile,
    follow: &mut Option<String>,
    open: &mut Option<String>,
) {
    let out = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    widgets::avatar(ui, &mut app.images, pr.avatar.as_deref(), pr.name(), 44.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            let own = app.account.as_ref().is_some_and(|a| a.id == pr.id);
                            ui.vertical(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(pr.name()).size(15.5).color(p.text),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("@{}", pr.handle)).color(p.muted),
                                    )
                                    .truncate(),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if !own {
                                        let following = pr.following.is_some();
                                        let label = if following { "Following" } else { "Follow" };
                                        let mut b = egui::Button::new(
                                            RichText::new(label).strong().color(if following {
                                                p.text
                                            } else {
                                                egui::Color32::WHITE
                                            }),
                                        )
                                        .corner_radius(egui::CornerRadius::same(14))
                                        .min_size(vec2(88.0, 28.0));
                                        if !following {
                                            b = b.fill(p.accent);
                                        }
                                        if ui.add(b).clicked() {
                                            *follow = Some(pr.id.clone());
                                        }
                                    }
                                },
                            );
                        });
                        if !pr.description.is_empty() {
                            let mut job = egui::text::LayoutJob::single_section(
                                pr.description.replace('\n', " "),
                                egui::TextFormat {
                                    font_id: egui::FontId::proportional(14.0),
                                    color: p.text,
                                    ..Default::default()
                                },
                            );
                            job.wrap = egui::text::TextWrapping {
                                max_rows: 2,
                                break_anywhere: false,
                                overflow_character: Some('\u{2026}'),
                                max_width: ui.available_width(),
                            };
                            ui.label(job);
                        }
                    });
                });
            });
    });
    if out.response.clicked() {
        *open = Some(pr.id.clone());
    }
    widgets::hline(ui, p);
}

fn posts(app: &mut App, ui: &mut Ui, p: Palette) {
    let list = std::mem::take(&mut app.search.posts);
    let mut act = None;
    let (mut more, mut retry) = (false, false);
    ScrollArea::vertical()
        .id_salt("search_posts")
        .auto_shrink(false)
        .show(ui, |ui| {
            widgets::centered(ui, COLUMN, |ui| {
                if !app.signed_in() && list.error.is_some() {
                    ui.add_space(10.0);
                    widgets::muted(
                        ui,
                        p,
                        "Searching posts may need an account on this server. Sign in and try again.",
                    );
                }
                for post in &list.items {
                    if let Some(a) = post::card(app, ui, post, &Opts::new("search")) {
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
                        empty: "No posts found.",
                    },
                );
            });
        });
    app.search.posts = list;
    if more {
        app.load_posts(false);
    }
    if retry {
        let reset = app.search.posts.items.is_empty();
        app.load_posts(reset);
    }
    if let Some(a) = act {
        apply(app, a);
    }
}
