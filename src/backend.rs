//! The network side of the app, as a trait.
//!
//! The UI only talks to [`Backend`] and only sees [`crate::model`] types. Bluesky is the one
//! implementation today ([`crate::atproto::AtprotoBackend`]); a Mastodon backend would implement
//! the same trait and map statuses, timelines and notifications onto the same model.
//!
//! All methods block: the app calls them from worker threads (see [`crate::net::spawn`]).

use anyhow::Result;

use crate::model::{
    AccountInfo, AuthorFilter, Draft, FeedItem, FeedRef, Notification, Page, Post, PostRef,
    Profile, Thread,
};

pub trait Backend: Send + Sync {
    /// Network name for the UI ("Bluesky").
    fn network(&self) -> &'static str;

    /// The signed-in account, `None` when browsing without one.
    fn account(&self) -> Option<AccountInfo>;

    /// Feeds to show as tabs: the timeline plus pinned and saved custom feeds.
    fn feeds(&self) -> Result<Vec<FeedRef>>;

    fn feed(&self, feed: &FeedRef, cursor: Option<&str>) -> Result<Page<FeedItem>>;

    fn thread(&self, post_uri: &str) -> Result<Thread>;

    fn profile(&self, actor: &str) -> Result<Profile>;

    fn author_feed(
        &self,
        actor: &str,
        filter: AuthorFilter,
        cursor: Option<&str>,
    ) -> Result<Page<FeedItem>>;

    fn search_people(&self, query: &str, cursor: Option<&str>) -> Result<Page<Profile>>;

    fn search_posts(&self, query: &str, cursor: Option<&str>) -> Result<Page<Post>>;

    fn notifications(&self, cursor: Option<&str>) -> Result<Page<Notification>>;

    fn unread_count(&self) -> Result<u32>;

    fn mark_notifications_seen(&self) -> Result<()>;

    /// Returns the URI of the new like record.
    fn like(&self, post: &PostRef) -> Result<String>;
    fn unlike(&self, like_record: &str) -> Result<()>;

    /// Returns the URI of the new repost record.
    fn repost(&self, post: &PostRef) -> Result<String>;
    fn unrepost(&self, repost_record: &str) -> Result<()>;

    /// Returns the URI of the new follow record.
    fn follow(&self, account_id: &str) -> Result<String>;
    fn unfollow(&self, follow_record: &str) -> Result<()>;

    /// Uploads media, builds rich text and creates the post.
    fn create_post(&self, draft: &Draft) -> Result<PostRef>;

    /// Address of the post on the network's own website (copy link, open in browser).
    fn post_url(&self, _post: &Post) -> Option<String> {
        None
    }

    /// Address of the account's page on the network's website.
    fn profile_url(&self, _handle: &str) -> Option<String> {
        None
    }

    /// Ends the session (server and local credential store).
    fn sign_out(&self);

    /// True when the stored session is dead and the user must sign in again.
    fn session_expired(&self) -> bool;
}
