//! Bluesky / AT Protocol: a small hand-written XRPC client.
//!
//! - [`lexicon`]  serde types for the `app.bsky.*` / `com.atproto.*` responses we read.
//! - [`convert`]  lexicon types -> [`crate::model`] (the UI never sees lexicon types).
//! - [`identity`] handle -> DID -> PDS resolution.
//! - [`session`]  session type and the OS-keychain token store.
//! - [`client`]   signed-in / public XRPC calls with token refresh.
//! - [`backend`]  the [`crate::backend::Backend`] implementation for Bluesky.

pub mod backend;
pub mod client;
pub mod convert;
pub mod identity;
pub mod lexicon;
pub mod session;

pub use backend::AtprotoBackend;
pub use client::AtpClient;

/// `at://<repo>/<collection>/<rkey>`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtUri {
    pub repo: String,
    pub collection: String,
    pub rkey: String,
}

pub fn parse_at_uri(uri: &str) -> Option<AtUri> {
    let rest = uri.strip_prefix("at://")?;
    let mut parts = rest.split('/');
    let repo = parts.next()?;
    let collection = parts.next()?;
    let rkey = parts.next()?;
    if repo.is_empty() || collection.is_empty() || rkey.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(AtUri {
        repo: repo.into(),
        collection: collection.into(),
        rkey: rkey.into(),
    })
}

/// A link to the post on bsky.app, for "copy link" and "open in browser".
pub fn web_url(uri: &str, handle: &str) -> Option<String> {
    let at = parse_at_uri(uri)?;
    (at.collection == "app.bsky.feed.post")
        .then(|| format!("https://bsky.app/profile/{handle}/post/{}", at.rkey))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_uri_parsing() {
        let u = parse_at_uri("at://did:plc:abc/app.bsky.feed.like/3kxyz").unwrap();
        assert_eq!(u.repo, "did:plc:abc");
        assert_eq!(u.collection, "app.bsky.feed.like");
        assert_eq!(u.rkey, "3kxyz");
        assert!(parse_at_uri("https://example.com").is_none());
        assert!(parse_at_uri("at://did:plc:abc/app.bsky.feed.like").is_none());
        assert!(parse_at_uri("at://did:plc:abc/a/b/c").is_none());
    }

    #[test]
    fn web_urls_only_for_posts() {
        assert_eq!(
            web_url("at://did:plc:abc/app.bsky.feed.post/3k", "bsky.app").as_deref(),
            Some("https://bsky.app/profile/bsky.app/post/3k")
        );
        assert_eq!(
            web_url("at://did:plc:abc/app.bsky.feed.like/3k", "x.y"),
            None
        );
    }
}
