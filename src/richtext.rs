//! Rich text: finding mentions, links and hashtags in text you write, counting graphemes, and
//! turning (untrusted) facets of text you read into safe segments for display.
//!
//! AT Protocol facets index into the text by **UTF-8 byte offsets**; everything here keeps to
//! that, so text with emoji or non-Latin scripts still lines up.

use unicode_segmentation::UnicodeSegmentation;

use crate::model::{Facet, FacetKind};

/// Maximum post length in graphemes.
pub const MAX_GRAPHEMES: usize = 300;

/// Number of user-perceived characters, which is how Bluesky limits a post.
pub fn grapheme_len(text: &str) -> usize {
    text.graphemes(true).count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detected {
    /// A handle without the leading `@`.
    Mention(String),
    Link(String),
    Tag(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub what: Detected,
}

/// Top-level domains accepted for links written without a scheme (`example.com`). The list is
/// short on purpose: `notes.txt` and `v1.2` should not become links.
const BARE_TLDS: &[&str] = &[
    "com", "org", "net", "io", "dev", "app", "social", "blog", "edu", "gov", "co", "me", "tv",
    "xyz", "ai", "us", "uk", "de", "fr", "es", "it", "nl", "se", "no", "fi", "pl", "tr", "jp",
    "kr", "cn", "in", "br", "ca", "au", "nz", "ru", "ch", "at", "be", "eu", "info", "news", "page",
    "site", "online", "tech", "cloud", "gg", "fm", "sh", "so", "ly", "to", "cc",
];

fn is_boundary_before(text: &str, i: usize) -> bool {
    match text[..i].chars().next_back() {
        None => true,
        Some(c) => c.is_whitespace() || c == '(',
    }
}

/// Valid handle (domain name with at least two labels), as the lexicon defines it.
pub fn is_valid_handle(h: &str) -> bool {
    if h.len() > 253 || !h.is_ascii() {
        return false;
    }
    let labels: Vec<&str> = h.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for l in &labels {
        if l.is_empty() || l.len() > 63 || l.starts_with('-') || l.ends_with('-') {
            return false;
        }
        if !l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return false;
        }
    }
    // The last label cannot start with a digit.
    !labels[labels.len() - 1].starts_with(|c: char| c.is_ascii_digit())
}

fn detect_mention(text: &str, at: usize) -> Option<Span> {
    let rest = &text[at + 1..];
    let len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'.' || *b == b'-')
        .count();
    let handle = rest[..len].trim_end_matches(['.', '-']);
    if !is_valid_handle(handle) {
        return None;
    }
    Some(Span {
        start: at,
        end: at + 1 + handle.len(),
        what: Detected::Mention(handle.to_ascii_lowercase()),
    })
}

/// Cuts trailing sentence punctuation and unbalanced closing parentheses off a URL candidate.
fn trim_url(mut s: &str) -> &str {
    loop {
        let Some(last) = s.chars().next_back() else {
            return s;
        };
        let cut = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | ']' | '}' | '>' => true,
            ')' => s.matches('(').count() < s.matches(')').count(),
            _ => false,
        };
        if !cut {
            return s;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
}

fn token_at(text: &str, start: usize) -> &str {
    let rest = &text[start..];
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    &rest[..end]
}

fn detect_link(text: &str, start: usize) -> Option<Span> {
    let token = token_at(text, start);
    let lower_has = |p: &str| {
        token
            .get(..p.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(p))
    };
    if lower_has("https://") || lower_has("http://") {
        let url = trim_url(token);
        let after = url.split_once("://")?.1;
        if after.is_empty() || !after.starts_with(|c: char| c.is_alphanumeric()) {
            return None;
        }
        return Some(Span {
            start,
            end: start + url.len(),
            what: Detected::Link(url.to_string()),
        });
    }
    // Bare domain: `example.com/path`.
    let first = token.chars().next()?;
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    let url = trim_url(token);
    let host_end = url.find(['/', '?', '#']).unwrap_or(url.len());
    let host = &url[..host_end];
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    if !labels.iter().all(|l| {
        !l.is_empty()
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        return None;
    }
    let tld = labels[labels.len() - 1].to_ascii_lowercase();
    if !BARE_TLDS.contains(&tld.as_str()) {
        return None;
    }
    Some(Span {
        start,
        end: start + url.len(),
        what: Detected::Link(format!("https://{url}")),
    })
}

fn detect_tag(text: &str, hash: usize) -> Option<Span> {
    let marker = text[hash..].chars().next()?;
    let body_start = hash + marker.len_utf8();
    let token = token_at(text, body_start);
    let tag = token.trim_end_matches(|c: char| {
        (c.is_ascii_punctuation() && c != '_') || matches!(c, '\u{2019}' | '\u{201d}' | '\u{2026}')
    });
    if tag.is_empty() || tag.starts_with('#') || tag.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if grapheme_len(tag) > 64 {
        return None;
    }
    Some(Span {
        start: hash,
        end: body_start + tag.len(),
        what: Detected::Tag(tag.to_string()),
    })
}

/// Finds every mention, link and hashtag in `text`, in order, without overlaps.
pub fn detect(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut skip_until = 0usize;
    for (i, c) in text.char_indices() {
        if i < skip_until {
            continue;
        }
        let found = match c {
            '@' if is_boundary_before(text, i) => detect_mention(text, i),
            '#' | '\u{ff03}'
                if i == 0
                    || text[..i]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_whitespace) =>
            {
                detect_tag(text, i)
            }
            c if c.is_ascii_alphanumeric() && is_boundary_before(text, i) => detect_link(text, i),
            _ => None,
        };
        if let Some(s) = found {
            skip_until = s.end;
            out.push(s);
        }
    }
    out
}

/// Turns detected spans into facets. Mentions are kept only when `resolve` finds the account
/// (handle -> id); unknown handles stay plain text, as in the official client.
pub fn build_facets(text: &str, resolve: &mut dyn FnMut(&str) -> Option<String>) -> Vec<Facet> {
    detect(text)
        .into_iter()
        .filter_map(|s| {
            let kind = match s.what {
                Detected::Mention(h) => FacetKind::Mention { id: resolve(&h)? },
                Detected::Link(uri) => FacetKind::Link { uri },
                Detected::Tag(tag) => FacetKind::Tag { tag },
            };
            Some(Facet {
                start: s.start,
                end: s.end,
                kind,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment<'a> {
    pub text: &'a str,
    /// Byte offset of `text` inside the whole string.
    pub start: usize,
    pub link: Option<&'a FacetKind>,
}

/// Splits `text` into plain and facet segments covering all of it. Facets from the network are
/// untrusted: out-of-range, empty, mid-character and overlapping ones are skipped instead of
/// causing a panic or garbled text.
pub fn segments<'a>(text: &'a str, facets: &'a [Facet]) -> Vec<Segment<'a>> {
    let mut sorted: Vec<&Facet> = facets.iter().collect();
    sorted.sort_by_key(|f| f.start);
    let mut out = Vec::new();
    let mut pos = 0usize;
    for f in sorted {
        if f.start >= f.end
            || f.end > text.len()
            || f.start < pos
            || !text.is_char_boundary(f.start)
            || !text.is_char_boundary(f.end)
        {
            continue;
        }
        if f.start > pos {
            out.push(Segment {
                text: &text[pos..f.start],
                start: pos,
                link: None,
            });
        }
        out.push(Segment {
            text: &text[f.start..f.end],
            start: f.start,
            link: Some(&f.kind),
        });
        pos = f.end;
    }
    if pos < text.len() {
        out.push(Segment {
            text: &text[pos..],
            start: pos,
            link: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(String, Detected)> {
        detect(text)
            .into_iter()
            .map(|s| (text[s.start..s.end].to_string(), s.what))
            .collect()
    }

    #[test]
    fn grapheme_counting_is_not_byte_or_char_counting() {
        assert_eq!(grapheme_len(""), 0);
        assert_eq!(grapheme_len("hello"), 5);
        // One family emoji = 1 grapheme (many chars, many bytes).
        assert_eq!(
            grapheme_len("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"),
            1
        );
        // "e" + combining acute = 1 grapheme.
        assert_eq!(grapheme_len("e\u{301}"), 1);
        assert_eq!(grapheme_len("\u{1F1F9}\u{1F1F7}"), 1);
        assert_eq!(grapheme_len("a\u{1F980}b"), 3);
    }

    #[test]
    fn detects_mention_link_and_tag() {
        let t = "hi @alice.bsky.social see https://example.com/a?b=1 #rust";
        let k = kinds(t);
        assert_eq!(
            k,
            vec![
                (
                    "@alice.bsky.social".into(),
                    Detected::Mention("alice.bsky.social".into())
                ),
                (
                    "https://example.com/a?b=1".into(),
                    Detected::Link("https://example.com/a?b=1".into())
                ),
                ("#rust".into(), Detected::Tag("rust".into())),
            ]
        );
    }

    #[test]
    fn trailing_punctuation_is_not_part_of_the_link() {
        let k = kinds("read https://example.com/post. Then (https://example.com/x) ok");
        assert_eq!(k[0].0, "https://example.com/post");
        assert_eq!(k[1].0, "https://example.com/x");
        // Balanced parentheses inside a URL are kept.
        let k = kinds("https://en.wikipedia.org/wiki/Rust_(language)");
        assert_eq!(k[0].0, "https://en.wikipedia.org/wiki/Rust_(language)");
    }

    #[test]
    fn bare_domains_need_a_known_tld() {
        let k = kinds("go to example.com/docs and notes.txt or v1.2");
        assert_eq!(
            k,
            vec![(
                "example.com/docs".into(),
                Detected::Link("https://example.com/docs".into())
            )]
        );
    }

    #[test]
    fn mention_rules() {
        // Needs a dot, a boundary before it and cannot be an e-mail address.
        assert!(kinds("@alice").is_empty());
        assert!(kinds("mail me at bob@example.com").is_empty());
        let k = kinds("(@bob.test.) thanks");
        assert_eq!(
            k,
            vec![("@bob.test".into(), Detected::Mention("bob.test".into()))]
        );
        // Handles are case-insensitive: stored lower-case.
        let k = kinds("@Alice.Bsky.Social");
        assert_eq!(k[0].1, Detected::Mention("alice.bsky.social".into()));
        assert!(!is_valid_handle("a.1"));
        assert!(!is_valid_handle("-a.com"));
        assert!(is_valid_handle("jay.bsky.team"));
    }

    #[test]
    fn tag_rules() {
        assert!(kinds("issue #123 fixed").is_empty());
        assert!(kinds("page#section").is_empty());
        let k = kinds("#rust, #\u{1F980}! and #a_b.");
        let tags: Vec<_> = k.iter().map(|(_, d)| d.clone()).collect();
        assert_eq!(
            tags,
            vec![
                Detected::Tag("rust".into()),
                Detected::Tag("\u{1F980}".into()),
                Detected::Tag("a_b".into())
            ]
        );
    }

    #[test]
    fn offsets_are_utf8_bytes() {
        let t = "\u{1F980} caf\u{e9} @a.b.test";
        let spans = detect(t);
        assert_eq!(spans.len(), 1);
        assert_eq!(&t[spans[0].start..spans[0].end], "@a.b.test");
        // The crab is 4 bytes, "café" is 5 bytes: the mention starts at byte 4 + 1 + 5 + 1.
        assert_eq!(spans[0].start, 11);
    }

    #[test]
    fn build_facets_drops_unresolvable_mentions() {
        let t = "@known.test and @ghost.test #x";
        let mut resolve = |h: &str| (h == "known.test").then(|| "did:plc:known".to_string());
        let f = build_facets(t, &mut resolve);
        assert_eq!(f.len(), 2);
        assert_eq!(
            f[0].kind,
            FacetKind::Mention {
                id: "did:plc:known".into()
            }
        );
        assert_eq!(f[1].kind, FacetKind::Tag { tag: "x".into() });
    }

    #[test]
    fn segments_cover_the_text_and_skip_bad_facets() {
        let text = "a\u{e9}b link end";
        let facets = vec![
            Facet {
                start: 5,
                end: 9,
                kind: FacetKind::Link { uri: "u".into() },
            },
            // In the middle of "é" (bytes 1..3): invalid, must be skipped.
            Facet {
                start: 2,
                end: 4,
                kind: FacetKind::Tag { tag: "x".into() },
            },
            // Out of range.
            Facet {
                start: 100,
                end: 120,
                kind: FacetKind::Tag { tag: "y".into() },
            },
            // Empty.
            Facet {
                start: 3,
                end: 3,
                kind: FacetKind::Tag { tag: "z".into() },
            },
        ];
        let segs = segments(text, &facets);
        let joined: String = segs.iter().map(|s| s.text).collect();
        assert_eq!(joined, text);
        let linked: Vec<_> = segs.iter().filter(|s| s.link.is_some()).collect();
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].text, "link");
        assert_eq!(linked[0].start, 5);
    }

    #[test]
    fn overlapping_facets_keep_the_first() {
        let text = "0123456789";
        let facets = vec![
            Facet {
                start: 0,
                end: 6,
                kind: FacetKind::Link { uri: "a".into() },
            },
            Facet {
                start: 4,
                end: 8,
                kind: FacetKind::Link { uri: "b".into() },
            },
        ];
        let segs = segments(text, &facets);
        assert_eq!(segs.iter().filter(|s| s.link.is_some()).count(), 1);
        assert_eq!(segs.iter().map(|s| s.text).collect::<String>(), text);
    }
}
