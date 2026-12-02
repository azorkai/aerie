//! The slice of the `app.bsky.*` / `com.atproto.*` lexicons the client reads.
//!
//! These types are deliberately forgiving: everything optional is defaulted and unknown fields
//! and unknown `$type`s are ignored, because the AppView adds fields all the time. They are
//! converted into [`crate::model`] by [`super::convert`] and never reach the UI.

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Label {
    #[serde(default)]
    pub val: String,
    #[serde(default)]
    pub neg: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ActorViewer {
    #[serde(default)]
    pub following: Option<String>,
    #[serde(default)]
    pub followed_by: Option<String>,
}

/// `profileViewBasic`, `profileView` and `profileViewDetailed` in one: the detailed one is a
/// superset.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Actor {
    pub did: String,
    pub handle: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub followers_count: Option<u32>,
    pub follows_count: Option<u32>,
    pub posts_count: Option<u32>,
    pub viewer: Option<ActorViewer>,
    pub labels: Vec<Label>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AspectRatio {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewImage {
    pub thumb: String,
    pub fullsize: String,
    pub alt: String,
    pub aspect_ratio: Option<AspectRatio>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ImagesView {
    #[serde(default)]
    pub images: Vec<ViewImage>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ViewExternal {
    pub uri: String,
    pub title: String,
    pub description: String,
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ExternalView {
    #[serde(default)]
    pub external: ViewExternal,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoView {
    pub thumbnail: Option<String>,
    pub alt: Option<String>,
    pub aspect_ratio: Option<AspectRatio>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "$type")]
pub enum EmbedView {
    #[serde(rename = "app.bsky.embed.images#view")]
    Images(ImagesView),
    #[serde(rename = "app.bsky.embed.external#view")]
    External(ExternalView),
    #[serde(rename = "app.bsky.embed.video#view")]
    Video(VideoView),
    #[serde(rename = "app.bsky.embed.record#view")]
    Record(RecordView),
    #[serde(rename = "app.bsky.embed.recordWithMedia#view")]
    RecordWithMedia(RecordWithMediaView),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RecordView {
    pub record: RecordKind,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RecordWithMediaView {
    pub record: RecordView,
    pub media: Box<EmbedView>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewRecord {
    pub uri: String,
    pub cid: String,
    pub author: Actor,
    pub value: Value,
    pub labels: Vec<Label>,
    pub embeds: Vec<EmbedView>,
}

impl Default for ViewRecord {
    fn default() -> Self {
        Self {
            uri: String::new(),
            cid: String::new(),
            author: Actor::default(),
            value: Value::Null,
            labels: Vec::new(),
            embeds: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneratorViewLite {
    pub display_name: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ListViewLite {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "$type")]
pub enum RecordKind {
    #[serde(rename = "app.bsky.embed.record#viewRecord")]
    Record(Box<ViewRecord>),
    #[serde(rename = "app.bsky.embed.record#viewNotFound")]
    NotFound,
    #[serde(rename = "app.bsky.embed.record#viewBlocked")]
    Blocked,
    #[serde(rename = "app.bsky.embed.record#viewDetached")]
    Detached,
    #[serde(rename = "app.bsky.feed.defs#generatorView")]
    Generator(GeneratorViewLite),
    #[serde(rename = "app.bsky.graph.defs#listView")]
    List(ListViewLite),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PostViewer {
    #[serde(default)]
    pub like: Option<String>,
    #[serde(default)]
    pub repost: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PostView {
    pub uri: String,
    pub cid: String,
    pub author: Actor,
    pub record: Value,
    pub embed: Option<EmbedView>,
    pub reply_count: Option<u32>,
    pub repost_count: Option<u32>,
    pub like_count: Option<u32>,
    pub quote_count: Option<u32>,
    pub viewer: Option<PostViewer>,
    pub labels: Vec<Label>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "$type")]
pub enum ReplyNode {
    #[serde(rename = "app.bsky.feed.defs#postView")]
    Post(Box<PostView>),
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReplyRef {
    pub parent: ReplyNode,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "$type")]
#[allow(clippy::large_enum_variant)]
pub enum FeedReason {
    #[serde(rename = "app.bsky.feed.defs#reasonRepost")]
    Repost { by: Actor },
    #[serde(rename = "app.bsky.feed.defs#reasonPin")]
    Pin,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FeedViewPost {
    pub post: PostView,
    #[serde(default)]
    pub reply: Option<ReplyRef>,
    #[serde(default)]
    pub reason: Option<FeedReason>,
}

/// A feed response. Items are kept as raw JSON so one malformed entry does not fail the page.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct FeedPage {
    #[serde(default)]
    pub feed: Vec<Value>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "$type")]
pub enum ThreadNode {
    #[serde(rename = "app.bsky.feed.defs#threadViewPost")]
    Post(Box<ThreadViewPost>),
    #[serde(rename = "app.bsky.feed.defs#notFoundPost")]
    NotFound,
    #[serde(rename = "app.bsky.feed.defs#blockedPost")]
    Blocked,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadViewPost {
    pub post: PostView,
    #[serde(default)]
    pub parent: Option<ThreadNode>,
    #[serde(default)]
    pub replies: Vec<ThreadNode>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadResponse {
    pub thread: ThreadNode,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationView {
    pub uri: String,
    pub author: Actor,
    pub reason: String,
    pub reason_subject: Option<String>,
    pub record: Value,
    pub is_read: bool,
    pub indexed_at: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct NotificationsPage {
    #[serde(default)]
    pub notifications: Vec<NotificationView>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct UnreadCount {
    #[serde(default)]
    pub count: u32,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ActorsPage {
    #[serde(default)]
    pub actors: Vec<Actor>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SearchPostsPage {
    #[serde(default)]
    pub posts: Vec<Value>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PostsResponse {
    #[serde(default)]
    pub posts: Vec<Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PreferencesResponse {
    #[serde(default)]
    pub preferences: Vec<Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneratorView {
    pub uri: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GeneratorsResponse {
    #[serde(default)]
    pub feeds: Vec<GeneratorView>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ListResponse {
    #[serde(default)]
    pub list: ListMeta,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ListMeta {
    pub name: String,
}

/// `com.atproto.repo.createRecord` / `putRecord` result.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct RecordRef {
    #[serde(default)]
    pub uri: String,
    #[serde(default)]
    pub cid: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct DidResponse {
    #[serde(default)]
    pub did: String,
}

/// Blob reference as returned by `com.atproto.repo.uploadBlob`; sent back verbatim.
#[derive(Debug, Clone, Deserialize)]
pub struct UploadBlobResponse {
    pub blob: Value,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct DidService {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default, rename = "serviceEndpoint")]
    pub endpoint: Value,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct DidDocument {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub service: Vec<DidService>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionResponse {
    pub access_jwt: String,
    pub refresh_jwt: String,
    pub handle: String,
    pub did: String,
    pub did_doc: Option<DidDocument>,
}
