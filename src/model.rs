//! The platform-neutral data model the UI works with.
//!
//! Nothing in here knows about the AT Protocol: the lexicon types live in [`crate::atproto`] and
//! are converted into these structs at the edge. A future Mastodon backend only has to produce
//! the same shapes (see [`crate::backend::Backend`]).

use crate::time;

/// Marker stored in [`Post::like`] / [`Post::repost`] while a create request is in flight.
pub const PENDING: &str = "pending";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Author {
    /// Stable account id (a DID on Bluesky).
    pub id: String,
    pub handle: String,
    pub display_name: String,
    pub avatar: Option<String>,
}

impl Author {
    /// Display name, or the handle when none is set.
    pub fn name(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.handle
        } else {
            &self.display_name
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FacetKind {
    Mention { id: String },
    Link { uri: String },
    Tag { tag: String },
}

/// A styled/clickable span of a post's text. `start..end` are **UTF-8 byte offsets**, as in the
/// AT Protocol. Facets coming from the network are untrusted: use [`crate::richtext::segments`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facet {
    pub start: usize,
    pub end: usize,
    pub kind: FacetKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Image {
    pub thumb: String,
    pub full: String,
    pub alt: String,
    pub aspect: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExternalCard {
    pub uri: String,
    pub title: String,
    pub description: String,
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VideoEmbed {
    pub thumbnail: Option<String>,
    pub alt: String,
    pub aspect: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotedPost {
    pub uri: String,
    pub cid: String,
    pub author: Author,
    pub text: String,
    pub facets: Vec<Facet>,
    pub created_at: i64,
    pub media: Vec<Image>,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Quote {
    Post(Box<QuotedPost>),
    /// Deleted, blocked or detached: the reason is shown in place of the post.
    Unavailable(String),
    /// A quoted feed, list or starter pack: a one-line description.
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Embed {
    #[default]
    None,
    Images(Vec<Image>),
    External(ExternalCard),
    Video(VideoEmbed),
    Quote(Quote),
    QuoteWithMedia(Quote, Box<Embed>),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PostRef {
    pub uri: String,
    pub cid: String,
}

/// What a reply must point to: the thread root and the post being answered.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReplyRefs {
    pub root: PostRef,
    pub parent: PostRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Post {
    pub uri: String,
    pub cid: String,
    pub author: Author,
    pub text: String,
    pub facets: Vec<Facet>,
    /// Unix seconds, 0 when unknown.
    pub created_at: i64,
    pub embed: Embed,
    pub reply_count: u32,
    pub repost_count: u32,
    pub like_count: u32,
    pub quote_count: u32,
    /// URI of the signed-in user's own like / repost record, if any ([`PENDING`] while in flight).
    pub like: Option<String>,
    pub repost: Option<String>,
    pub labels: Vec<String>,
    /// Present when this post is itself a reply (from the record).
    pub reply_to: Option<ReplyRefs>,
}

impl Post {
    pub fn post_ref(&self) -> PostRef {
        PostRef {
            uri: self.uri.clone(),
            cid: self.cid.clone(),
        }
    }

    /// The reply references for answering this post: its own thread root, or itself when it is
    /// a top-level post.
    pub fn reply_target(&self) -> ReplyRefs {
        let parent = self.post_ref();
        let root = self
            .reply_to
            .as_ref()
            .map(|r| r.root.clone())
            .unwrap_or_else(|| parent.clone());
        ReplyRefs { root, parent }
    }

    pub fn liked(&self) -> bool {
        self.like.is_some()
    }

    pub fn reposted(&self) -> bool {
        self.repost.is_some()
    }

    /// Optimistic update: show the like immediately. Returns false when a like/unlike is already
    /// pending or the post is already liked.
    pub fn begin_like(&mut self) -> bool {
        if self.like.is_some() {
            return false;
        }
        self.like = Some(PENDING.into());
        self.like_count = self.like_count.saturating_add(1);
        true
    }

    /// The server accepted the like: remember the record so it can be undone later.
    pub fn finish_like(&mut self, record: String) {
        if self.like.as_deref() == Some(PENDING) {
            self.like = Some(record);
        }
    }

    /// The like request failed: undo the optimistic change.
    pub fn revert_like(&mut self) {
        if self.like.as_deref() == Some(PENDING) {
            self.like = None;
            self.like_count = self.like_count.saturating_sub(1);
        }
    }

    /// Optimistic unlike. Returns the record to delete, or `None` when there is nothing to undo
    /// (not liked, or the like has not been confirmed yet).
    pub fn begin_unlike(&mut self) -> Option<String> {
        match self.like.as_deref() {
            Some(PENDING) | None => None,
            Some(_) => {
                self.like_count = self.like_count.saturating_sub(1);
                self.like.take()
            }
        }
    }

    pub fn revert_unlike(&mut self, record: String) {
        if self.like.is_none() {
            self.like = Some(record);
            self.like_count = self.like_count.saturating_add(1);
        }
    }

    pub fn begin_repost(&mut self) -> bool {
        if self.repost.is_some() {
            return false;
        }
        self.repost = Some(PENDING.into());
        self.repost_count = self.repost_count.saturating_add(1);
        true
    }

    pub fn finish_repost(&mut self, record: String) {
        if self.repost.as_deref() == Some(PENDING) {
            self.repost = Some(record);
        }
    }

    pub fn revert_repost(&mut self) {
        if self.repost.as_deref() == Some(PENDING) {
            self.repost = None;
            self.repost_count = self.repost_count.saturating_sub(1);
        }
    }

    pub fn begin_unrepost(&mut self) -> Option<String> {
        match self.repost.as_deref() {
            Some(PENDING) | None => None,
            Some(_) => {
                self.repost_count = self.repost_count.saturating_sub(1);
                self.repost.take()
            }
        }
    }

    pub fn revert_unrepost(&mut self, record: String) {
        if self.repost.is_none() {
            self.repost = Some(record);
            self.repost_count = self.repost_count.saturating_add(1);
        }
    }

    /// Why the post should be folded behind a warning, from its moderation labels.
    pub fn content_warning(&self) -> Option<&'static str> {
        warning_for(&self.labels)
    }

    pub fn age(&self, now: i64) -> String {
        time::relative(self.created_at, now)
    }
}

/// Labels that hide media/text behind a "show anyway" button by default.
pub fn warning_for(labels: &[String]) -> Option<&'static str> {
    labels.iter().find_map(|l| match l.as_str() {
        "porn" | "sexual" => Some("Adult content"),
        "nudity" => Some("Nudity"),
        "graphic-media" | "gore" => Some("Graphic media"),
        "!warn" => Some("Content warning"),
        _ => None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Repost(Author),
    Pinned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedItem {
    pub post: Post,
    pub reason: Option<Reason>,
    /// Author of the post this one replies to, for the "Replying to @x" line.
    pub reply_parent: Option<Author>,
}

impl FeedItem {
    pub fn plain(post: Post) -> Self {
        Self {
            post,
            reason: None,
            reply_parent: None,
        }
    }

    /// Identity of a timeline entry: a post and each distinct reposter count separately.
    pub fn key(&self) -> String {
        match &self.reason {
            Some(Reason::Repost(by)) => format!("{}|repost|{}", self.post.uri, by.id),
            Some(Reason::Pinned) => format!("{}|pin", self.post.uri),
            None => self.post.uri.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub cursor: Option<String>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            cursor: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Profile {
    pub id: String,
    pub handle: String,
    pub display_name: String,
    pub description: String,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub followers: u32,
    pub follows: u32,
    pub posts: u32,
    /// URI of our follow record when we follow this account ([`PENDING`] while in flight).
    pub following: Option<String>,
    pub followed_by: bool,
    pub labels: Vec<String>,
}

impl Profile {
    pub fn name(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.handle
        } else {
            &self.display_name
        }
    }

    pub fn author(&self) -> Author {
        Author {
            id: self.id.clone(),
            handle: self.handle.clone(),
            display_name: self.display_name.clone(),
            avatar: self.avatar.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadEntry {
    Post(Box<Post>),
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadReply {
    pub entry: ThreadEntry,
    /// 1 = direct reply to the focus post.
    pub depth: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    /// Oldest first, ending with the parent of the focus post.
    pub ancestors: Vec<ThreadEntry>,
    pub focus: Post,
    /// Depth-first order, ready to draw top to bottom.
    pub replies: Vec<ThreadReply>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifKind {
    Like,
    Repost,
    Follow,
    Mention,
    Reply,
    Quote,
    Other(String),
}

impl NotifKind {
    pub fn verb(&self) -> &str {
        match self {
            NotifKind::Like => "liked your post",
            NotifKind::Repost => "reposted your post",
            NotifKind::Follow => "followed you",
            NotifKind::Mention => "mentioned you",
            NotifKind::Reply => "replied to you",
            NotifKind::Quote => "quoted your post",
            NotifKind::Other(s) => s,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: String,
    pub author: Author,
    pub kind: NotifKind,
    /// The post this is about (liked / reposted post, or the reply / mention itself).
    pub subject_uri: Option<String>,
    /// Text of the related post, when known.
    pub preview: Option<String>,
    pub created_at: i64,
    pub read: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedKind {
    /// The home timeline: accounts you follow.
    Timeline,
    /// A custom feed (feed generator) by its record URI.
    Generator(String),
    /// A list used as a feed.
    List(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedRef {
    pub kind: FeedKind,
    pub title: String,
    pub pinned: bool,
}

impl FeedRef {
    pub fn timeline() -> Self {
        Self {
            kind: FeedKind::Timeline,
            title: "Following".into(),
            pinned: true,
        }
    }

    pub fn id(&self) -> String {
        match &self.kind {
            FeedKind::Timeline => "timeline".into(),
            FeedKind::Generator(u) => format!("feed:{u}"),
            FeedKind::List(u) => format!("list:{u}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthorFilter {
    #[default]
    Posts,
    Replies,
    Media,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftImage {
    /// Already prepared for upload (see [`crate::media`]).
    pub data: Vec<u8>,
    pub mime: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Draft {
    pub text: String,
    pub images: Vec<DraftImage>,
    pub reply: Option<ReplyRefs>,
    pub quote: Option<PostRef>,
}

/// Who is signed in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccountInfo {
    pub id: String,
    pub handle: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post() -> Post {
        Post {
            uri: "at://did:plc:a/app.bsky.feed.post/1".into(),
            cid: "c1".into(),
            like_count: 4,
            repost_count: 2,
            ..Default::default()
        }
    }

    #[test]
    fn like_is_optimistic_then_confirmed() {
        let mut p = post();
        assert!(p.begin_like());
        assert!(p.liked() && p.like_count == 5);
        // A second click while pending does nothing.
        assert!(!p.begin_like());
        assert_eq!(p.begin_unlike(), None);
        p.finish_like("at://did:plc:me/app.bsky.feed.like/9".into());
        assert_eq!(
            p.like.as_deref(),
            Some("at://did:plc:me/app.bsky.feed.like/9")
        );
        assert_eq!(p.like_count, 5);
    }

    #[test]
    fn failed_like_is_reverted() {
        let mut p = post();
        p.begin_like();
        p.revert_like();
        assert!(!p.liked());
        assert_eq!(p.like_count, 4);
        // Reverting without a pending like never goes below the real count.
        p.revert_like();
        assert_eq!(p.like_count, 4);
    }

    #[test]
    fn unlike_returns_record_and_can_be_reverted() {
        let mut p = post();
        p.like = Some("at://like/1".into());
        assert_eq!(p.begin_unlike().as_deref(), Some("at://like/1"));
        assert!(!p.liked());
        assert_eq!(p.like_count, 3);
        p.revert_unlike("at://like/1".into());
        assert!(p.liked());
        assert_eq!(p.like_count, 4);
    }

    #[test]
    fn repost_mirrors_like() {
        let mut p = post();
        assert!(p.begin_repost());
        assert_eq!(p.repost_count, 3);
        p.finish_repost("at://repost/1".into());
        assert_eq!(p.begin_unrepost().as_deref(), Some("at://repost/1"));
        assert_eq!(p.repost_count, 2);
        p.revert_unrepost("at://repost/1".into());
        assert!(p.reposted());
        assert_eq!(p.repost_count, 3);
    }

    #[test]
    fn counts_never_underflow() {
        let mut p = Post {
            like: Some("at://like/1".into()),
            ..Default::default()
        };
        assert!(p.begin_unlike().is_some());
        assert_eq!(p.like_count, 0);
    }

    #[test]
    fn reply_target_uses_thread_root() {
        let mut p = post();
        let top = p.reply_target();
        assert_eq!(top.root.uri, p.uri);
        assert_eq!(top.parent.uri, p.uri);
        p.reply_to = Some(ReplyRefs {
            root: PostRef {
                uri: "at://root".into(),
                cid: "rc".into(),
            },
            parent: PostRef {
                uri: "at://mid".into(),
                cid: "mc".into(),
            },
        });
        let t = p.reply_target();
        assert_eq!(t.root.uri, "at://root");
        assert_eq!(t.parent.uri, p.uri);
    }

    #[test]
    fn content_warning_labels() {
        let mut p = post();
        assert_eq!(p.content_warning(), None);
        p.labels = vec!["porn".into()];
        assert_eq!(p.content_warning(), Some("Adult content"));
        p.labels = vec!["something-else".into()];
        assert_eq!(p.content_warning(), None);
    }

    #[test]
    fn feed_item_keys_distinguish_reposters() {
        let a = Author {
            id: "did:a".into(),
            ..Default::default()
        };
        let mut i1 = FeedItem::plain(post());
        let mut i2 = i1.clone();
        i1.reason = Some(Reason::Repost(a));
        assert_ne!(i1.key(), i2.key());
        i2.reason = None;
        assert_eq!(i2.key(), post().uri);
    }
}
