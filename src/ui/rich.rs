//! Post text with clickable mentions, links and hashtags.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Label, Sense, Ui};

use crate::model::{Facet, FacetKind};
use crate::richtext;

/// What the user clicked inside a piece of text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    /// A mention: the account id (or the handle for locally detected ones).
    Mention(String),
    Link(String),
    Tag(String),
}

/// Byte offset of the `n`-th character (clamped to the end).
pub fn byte_of_char(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

/// The facet that contains byte offset `at`, if any. Uses the validated segments, so facets
/// from the network that are out of range or overlapping can never match.
pub fn link_at<'a>(text: &'a str, facets: &'a [Facet], at: usize) -> Option<&'a FacetKind> {
    richtext::segments(text, facets)
        .into_iter()
        .find(|s| s.link.is_some() && at >= s.start && at < s.start + s.text.len())
        .and_then(|s| s.link)
}

fn to_click(k: &FacetKind) -> Click {
    match k {
        FacetKind::Mention { id } => Click::Mention(id.clone()),
        FacetKind::Link { uri } => Click::Link(uri.clone()),
        FacetKind::Tag { tag } => Click::Tag(tag.clone()),
    }
}

/// Lays out `text` (wrapped to the available width), draws it and reports a click on a link.
/// Optionally cut after `max_chars` characters (adds an ellipsis).
pub fn show(
    ui: &mut Ui,
    text: &str,
    facets: &[Facet],
    size: f32,
    color: Color32,
    link_color: Color32,
    max_chars: Option<usize>,
) -> Option<Click> {
    let (shown, cut) = match max_chars {
        Some(n) if text.chars().count() > n => (&text[..byte_of_char(text, n)], true),
        _ => (text, false),
    };
    if shown.is_empty() {
        return None;
    }
    let font = FontId::proportional(size);
    let mut job = LayoutJob::default();
    for seg in richtext::segments(shown, facets) {
        let c = if seg.link.is_some() {
            link_color
        } else {
            color
        };
        job.append(
            seg.text,
            0.0,
            TextFormat {
                font_id: font.clone(),
                color: c,
                line_height: Some(size * 1.4),
                ..Default::default()
            },
        );
    }
    if cut {
        job.append(
            "\u{2026}",
            0.0,
            TextFormat {
                font_id: font,
                color,
                ..Default::default()
            },
        );
    }
    let (pos, galley, resp) = Label::new(job)
        .selectable(false)
        .sense(Sense::click())
        .layout_in_ui(ui);
    ui.painter().galley(pos, galley.clone(), color);

    let hover = resp.hover_pos()?;
    let cursor = galley.cursor_from_pos(hover - pos);
    let at = byte_of_char(shown, cursor.index.0);
    // `cursor_from_pos` snaps to the nearest character even outside the text; only react inside.
    if !galley.rect.expand(2.0).contains(hover - pos.to_vec2()) {
        return None;
    }
    let hit = link_at(shown, facets, at)?;
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    resp.clicked().then(|| to_click(hit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facet(start: usize, end: usize) -> Facet {
        Facet {
            start,
            end,
            kind: FacetKind::Link {
                uri: "https://x.test".into(),
            },
        }
    }

    #[test]
    fn char_to_byte_offsets_handle_multibyte_text() {
        let t = "a\u{e9}\u{1F600}b";
        assert_eq!(byte_of_char(t, 0), 0);
        assert_eq!(byte_of_char(t, 1), 1);
        assert_eq!(byte_of_char(t, 2), 3);
        assert_eq!(byte_of_char(t, 3), 7);
        assert_eq!(byte_of_char(t, 99), t.len());
    }

    #[test]
    fn link_lookup_uses_byte_ranges() {
        let t = "see x.test now";
        let f = [facet(4, 10)];
        assert!(link_at(t, &f, 3).is_none());
        assert!(link_at(t, &f, 4).is_some());
        assert!(link_at(t, &f, 9).is_some());
        assert!(link_at(t, &f, 10).is_none());
    }

    #[test]
    fn invalid_facets_never_match() {
        let t = "h\u{e9}llo";
        // Splits the two-byte character, and one past the end.
        let f = [facet(2, 4), facet(3, 99)];
        for at in 0..t.len() {
            assert!(link_at(t, &f, at).is_none());
        }
    }
}
