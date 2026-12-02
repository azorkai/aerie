//! [`Backend`] for Bluesky.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use super::client::AtpClient;
use super::convert;
use super::lexicon::{
    ActorsPage, DidResponse, FeedPage, GeneratorsResponse, ListResponse, NotificationsPage,
    PostsResponse, PreferencesResponse, SearchPostsPage, ThreadNode, ThreadResponse, UnreadCount,
};
use super::{AtUri, parse_at_uri};
use crate::backend::Backend;
use crate::http::Http;
use crate::model::{
    AccountInfo, AuthorFilter, Draft, Facet, FacetKind, FeedItem, FeedKind, FeedRef, Notification,
    Page, Post, PostRef, Profile, Thread,
};
use crate::richtext::{self, MAX_GRAPHEMES};
use crate::time;

/// Bluesky's "Discover" feed, shown when an account has no saved feeds.
pub const DISCOVER_URI: &str =
    "at://did:plc:z72i7hdynmk6r22z27h6tvur/app.bsky.feed.generator/whats-hot";
const PAGE: &str = "30";
const MAX_IMAGES: usize = 4;

pub struct AtprotoBackend {
    client: Arc<AtpClient>,
}

impl AtprotoBackend {
    pub fn new(client: Arc<AtpClient>) -> Self {
        Self { client }
    }

    /// No account: public AppView, read-only.
    pub fn guest(http: Arc<dyn Http>) -> Self {
        Self::new(Arc::new(AtpClient::public(http)))
    }

    pub fn client(&self) -> &Arc<AtpClient> {
        &self.client
    }

    fn did(&self) -> Result<String> {
        self.client
            .did()
            .ok_or_else(|| anyhow!("You need to sign in to do that."))
    }

    fn create_record(&self, collection: &str, record: Value) -> Result<String> {
        let did = self.did()?;
        let out: super::lexicon::RecordRef = self.client.procedure(
            "com.atproto.repo.createRecord",
            &json!({"repo": did, "collection": collection, "record": record}),
        )?;
        if out.uri.is_empty() {
            bail!("The server did not return the new record.");
        }
        Ok(out.uri)
    }

    /// Deletes one of our own records; refuses URIs that are not ours or not the expected type.
    fn delete_record(&self, uri: &str, collection: &str) -> Result<()> {
        let did = self.did()?;
        let AtUri {
            repo,
            collection: found,
            rkey,
        } = parse_at_uri(uri).ok_or_else(|| anyhow!("Not a record address: {uri}"))?;
        if repo != did || found != collection {
            bail!("Refusing to delete a record that is not yours ({found}).");
        }
        self.client.procedure_unit(
            "com.atproto.repo.deleteRecord",
            &json!({"repo": did, "collection": collection, "rkey": rkey}),
        )
    }

    fn generator_titles(&self, uris: &[String]) -> HashMap<String, String> {
        let mut out = HashMap::new();
        for chunk in uris.chunks(25) {
            let params: Vec<(&str, &str)> = chunk.iter().map(|u| ("feeds", u.as_str())).collect();
            match self
                .client
                .query::<GeneratorsResponse>("app.bsky.feed.getFeedGenerators", &params)
            {
                Ok(r) => {
                    for g in r.feeds {
                        out.insert(g.uri, g.display_name);
                    }
                }
                Err(e) => log::debug!("feed titles unavailable: {e:#}"),
            }
        }
        out
    }

    fn list_title(&self, uri: &str) -> Option<String> {
        self.client
            .query::<ListResponse>("app.bsky.graph.getList", &[("list", uri), ("limit", "1")])
            .ok()
            .map(|r| r.list.name)
            .filter(|n| !n.is_empty())
    }
}

fn with_cursor<'a>(
    mut p: Vec<(&'a str, &'a str)>,
    cursor: Option<&'a str>,
) -> Vec<(&'a str, &'a str)> {
    if let Some(c) = cursor.filter(|c| !c.is_empty()) {
        p.push(("cursor", c));
    }
    p
}

/// Feed entries from the saved-feeds preference: `(kind, value, pinned)`.
fn saved_feed_items(prefs: &[Value]) -> Vec<(String, String, bool)> {
    for p in prefs {
        match p.get("$type").and_then(Value::as_str) {
            Some("app.bsky.actor.defs#savedFeedsPrefV2") => {
                return p
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|i| {
                                Some((
                                    i.get("type")?.as_str()?.to_string(),
                                    i.get("value")?.as_str()?.to_string(),
                                    i.get("pinned").and_then(Value::as_bool).unwrap_or(false),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            Some("app.bsky.actor.defs#savedFeedsPref") => {
                // Legacy preference: lists of generator URIs.
                let uris = |k: &str, pinned: bool| -> Vec<(String, String, bool)> {
                    p.get(k)
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(|u| ("feed".to_string(), u.to_string(), pinned))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let mut v = vec![("timeline".to_string(), "following".to_string(), true)];
                v.extend(uris("pinned", true));
                v.extend(uris("saved", false));
                return v;
            }
            _ => {}
        }
    }
    Vec::new()
}

/// Pinned feeds first (the tabs), then the saved ones, in the order the account stores them.
fn order_feeds(items: Vec<(String, String, bool)>) -> Vec<(String, String, bool)> {
    let (mut pinned, saved): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.2);
    pinned.extend(saved);
    pinned
}

fn tail(uri: &str) -> String {
    uri.rsplit('/').next().unwrap_or(uri).to_string()
}

fn facet_json(f: &Facet) -> Value {
    let feature = match &f.kind {
        FacetKind::Mention { id } => json!({"$type": "app.bsky.richtext.facet#mention", "did": id}),
        FacetKind::Link { uri } => json!({"$type": "app.bsky.richtext.facet#link", "uri": uri}),
        FacetKind::Tag { tag } => json!({"$type": "app.bsky.richtext.facet#tag", "tag": tag}),
    };
    json!({"index": {"byteStart": f.start, "byteEnd": f.end}, "features": [feature]})
}

/// An `app.bsky.feed.post` record. `blobs` are the uploaded images, parallel to `draft.images`.
pub fn build_post_record(
    draft: &Draft,
    text: &str,
    facets: &[Facet],
    blobs: &[Value],
    now: i64,
) -> Value {
    let mut rec = json!({
        "$type": "app.bsky.feed.post",
        "text": text,
        "createdAt": time::format_rfc3339(now),
    });
    if !facets.is_empty() {
        rec["facets"] = Value::Array(facets.iter().map(facet_json).collect());
    }
    if let Some(r) = &draft.reply {
        rec["reply"] = json!({
            "root": {"uri": r.root.uri, "cid": r.root.cid},
            "parent": {"uri": r.parent.uri, "cid": r.parent.cid},
        });
    }
    let images = (!blobs.is_empty()).then(|| {
        json!({
            "$type": "app.bsky.embed.images",
            "images": draft.images.iter().zip(blobs).map(|(img, blob)| {
                let mut o = json!({"image": blob, "alt": img.alt});
                if img.width > 0 && img.height > 0 {
                    o["aspectRatio"] = json!({"width": img.width, "height": img.height});
                }
                o
            }).collect::<Vec<_>>(),
        })
    });
    let quote = draft
        .quote
        .as_ref()
        .map(|q| json!({"$type": "app.bsky.embed.record", "record": {"uri": q.uri, "cid": q.cid}}));
    rec["embed"] = match (quote, images) {
        (Some(q), Some(i)) => json!({
            "$type": "app.bsky.embed.recordWithMedia", "record": q, "media": i,
        }),
        (Some(q), None) => q,
        (None, Some(i)) => i,
        (None, None) => return rec,
    };
    rec
}

/// Checks a draft against Bluesky's limits and returns the text to send (trimmed).
pub fn validate_draft(draft: &Draft) -> Result<String> {
    let text = draft.text.trim().to_string();
    if text.is_empty() && draft.images.is_empty() {
        bail!("Write something or attach a picture first.");
    }
    let n = richtext::grapheme_len(&text);
    if n > MAX_GRAPHEMES {
        bail!("The post is {n} characters; the limit is {MAX_GRAPHEMES}.");
    }
    if draft.images.len() > MAX_IMAGES {
        bail!("A post can have at most {MAX_IMAGES} pictures.");
    }
    Ok(text)
}

impl Backend for AtprotoBackend {
    fn network(&self) -> &'static str {
        "Bluesky"
    }

    fn account(&self) -> Option<AccountInfo> {
        Some(AccountInfo {
            id: self.client.did()?,
            handle: self.client.handle().unwrap_or_default(),
        })
    }

    fn feeds(&self) -> Result<Vec<FeedRef>> {
        let discover = || FeedRef {
            kind: FeedKind::Generator(DISCOVER_URI.into()),
            title: "Discover".into(),
            pinned: true,
        };
        if !self.client.is_signed_in() {
            return Ok(vec![discover()]);
        }
        let prefs: PreferencesResponse = self.client.query("app.bsky.actor.getPreferences", &[])?;
        let items = order_feeds(saved_feed_items(&prefs.preferences));
        if items.is_empty() {
            return Ok(vec![FeedRef::timeline(), discover()]);
        }
        let gen_uris: Vec<String> = items
            .iter()
            .filter(|i| i.0 == "feed")
            .map(|i| i.1.clone())
            .collect();
        let titles = self.generator_titles(&gen_uris);
        let mut out = Vec::new();
        for (kind, value, pinned) in items {
            let feed = match kind.as_str() {
                "timeline" => FeedRef {
                    pinned,
                    ..FeedRef::timeline()
                },
                "feed" => FeedRef {
                    title: titles.get(&value).cloned().unwrap_or_else(|| tail(&value)),
                    kind: FeedKind::Generator(value),
                    pinned,
                },
                "list" => FeedRef {
                    title: self.list_title(&value).unwrap_or_else(|| "List".into()),
                    kind: FeedKind::List(value),
                    pinned,
                },
                _ => continue,
            };
            out.push(feed);
        }
        if out.is_empty() {
            out = vec![FeedRef::timeline(), discover()];
        }
        Ok(out)
    }

    fn feed(&self, feed: &FeedRef, cursor: Option<&str>) -> Result<Page<FeedItem>> {
        let page: FeedPage = match &feed.kind {
            FeedKind::Timeline => self.client.query(
                "app.bsky.feed.getTimeline",
                &with_cursor(vec![("limit", PAGE)], cursor),
            )?,
            FeedKind::Generator(uri) => self.client.query(
                "app.bsky.feed.getFeed",
                &with_cursor(vec![("feed", uri.as_str()), ("limit", PAGE)], cursor),
            )?,
            FeedKind::List(uri) => self.client.query(
                "app.bsky.feed.getListFeed",
                &with_cursor(vec![("list", uri.as_str()), ("limit", PAGE)], cursor),
            )?,
        };
        Ok(convert::feed_page(page))
    }

    fn thread(&self, post_uri: &str) -> Result<Thread> {
        let r: ThreadResponse = self.client.query(
            "app.bsky.feed.getPostThread",
            &[("uri", post_uri), ("depth", "6"), ("parentHeight", "40")],
        )?;
        match r.thread {
            ThreadNode::Post(t) => Ok(convert::thread(&t)),
            ThreadNode::NotFound => bail!("This post was deleted or does not exist."),
            ThreadNode::Blocked => bail!("This post is not available (blocked)."),
            ThreadNode::Unknown => bail!("This post could not be loaded."),
        }
    }

    fn profile(&self, actor: &str) -> Result<Profile> {
        let a: super::lexicon::Actor = self
            .client
            .query("app.bsky.actor.getProfile", &[("actor", actor)])?;
        Ok(convert::profile(&a))
    }

    fn author_feed(
        &self,
        actor: &str,
        filter: AuthorFilter,
        cursor: Option<&str>,
    ) -> Result<Page<FeedItem>> {
        let filter = match filter {
            AuthorFilter::Posts => "posts_no_replies",
            AuthorFilter::Replies => "posts_with_replies",
            AuthorFilter::Media => "posts_with_media",
        };
        let page: FeedPage = self.client.query(
            "app.bsky.feed.getAuthorFeed",
            &with_cursor(
                vec![("actor", actor), ("filter", filter), ("limit", PAGE)],
                cursor,
            ),
        )?;
        Ok(convert::feed_page(page))
    }

    fn search_people(&self, query: &str, cursor: Option<&str>) -> Result<Page<Profile>> {
        let r: ActorsPage = self.client.query(
            "app.bsky.actor.searchActors",
            &with_cursor(vec![("q", query), ("limit", "25")], cursor),
        )?;
        Ok(Page {
            items: r.actors.iter().map(convert::profile).collect(),
            cursor: r.cursor.filter(|c| !c.is_empty()),
        })
    }

    fn search_posts(&self, query: &str, cursor: Option<&str>) -> Result<Page<Post>> {
        let r: SearchPostsPage = self.client.query(
            "app.bsky.feed.searchPosts",
            &with_cursor(vec![("q", query), ("limit", "25")], cursor),
        )?;
        Ok(Page {
            items: convert::posts(r.posts),
            cursor: r.cursor.filter(|c| !c.is_empty()),
        })
    }

    fn notifications(&self, cursor: Option<&str>) -> Result<Page<Notification>> {
        let r: NotificationsPage = self.client.query(
            "app.bsky.notification.listNotifications",
            &with_cursor(vec![("limit", "40")], cursor),
        )?;
        let mut items: Vec<Notification> =
            r.notifications.iter().map(convert::notification).collect();
        // Likes and reposts point at one of our posts: fetch their text for the preview line.
        let mut wanted: Vec<String> = items
            .iter()
            .filter(|n| n.preview.is_none())
            .filter_map(|n| n.subject_uri.clone())
            .collect();
        wanted.sort();
        wanted.dedup();
        wanted.truncate(25);
        if !wanted.is_empty() {
            let params: Vec<(&str, &str)> = wanted.iter().map(|u| ("uris", u.as_str())).collect();
            match self
                .client
                .query::<PostsResponse>("app.bsky.feed.getPosts", &params)
            {
                Ok(p) => {
                    let texts: HashMap<String, String> = convert::posts(p.posts)
                        .into_iter()
                        .map(|p| (p.uri, p.text))
                        .collect();
                    for n in &mut items {
                        if n.preview.is_none()
                            && let Some(t) = n.subject_uri.as_ref().and_then(|u| texts.get(u))
                        {
                            n.preview = Some(t.clone());
                        }
                    }
                }
                Err(e) => log::debug!("notification previews unavailable: {e:#}"),
            }
        }
        Ok(Page {
            items,
            cursor: r.cursor.filter(|c| !c.is_empty()),
        })
    }

    fn unread_count(&self) -> Result<u32> {
        let c: UnreadCount = self
            .client
            .query("app.bsky.notification.getUnreadCount", &[])?;
        Ok(c.count)
    }

    fn mark_notifications_seen(&self) -> Result<()> {
        self.client.procedure_unit(
            "app.bsky.notification.updateSeen",
            &json!({"seenAt": time::format_rfc3339(time::now_secs())}),
        )
    }

    fn like(&self, post: &PostRef) -> Result<String> {
        self.create_record(
            "app.bsky.feed.like",
            json!({
                "$type": "app.bsky.feed.like",
                "subject": {"uri": post.uri, "cid": post.cid},
                "createdAt": time::format_rfc3339(time::now_secs()),
            }),
        )
    }

    fn unlike(&self, like_record: &str) -> Result<()> {
        self.delete_record(like_record, "app.bsky.feed.like")
    }

    fn repost(&self, post: &PostRef) -> Result<String> {
        self.create_record(
            "app.bsky.feed.repost",
            json!({
                "$type": "app.bsky.feed.repost",
                "subject": {"uri": post.uri, "cid": post.cid},
                "createdAt": time::format_rfc3339(time::now_secs()),
            }),
        )
    }

    fn unrepost(&self, repost_record: &str) -> Result<()> {
        self.delete_record(repost_record, "app.bsky.feed.repost")
    }

    fn follow(&self, account_id: &str) -> Result<String> {
        self.create_record(
            "app.bsky.graph.follow",
            json!({
                "$type": "app.bsky.graph.follow",
                "subject": account_id,
                "createdAt": time::format_rfc3339(time::now_secs()),
            }),
        )
    }

    fn unfollow(&self, follow_record: &str) -> Result<()> {
        self.delete_record(follow_record, "app.bsky.graph.follow")
    }

    fn create_post(&self, draft: &Draft) -> Result<PostRef> {
        let text = validate_draft(draft)?;
        let mut cache: HashMap<String, Option<String>> = HashMap::new();
        let mut resolve = |handle: &str| -> Option<String> {
            cache
                .entry(handle.to_string())
                .or_insert_with(|| {
                    self.client
                        .query::<DidResponse>(
                            "com.atproto.identity.resolveHandle",
                            &[("handle", handle)],
                        )
                        .ok()
                        .map(|d| d.did)
                        .filter(|d| !d.is_empty())
                })
                .clone()
        };
        let facets = richtext::build_facets(&text, &mut resolve);
        let mut blobs = Vec::new();
        for (i, img) in draft.images.iter().enumerate() {
            let blob = self
                .client
                .upload_blob(&img.data, &img.mime)
                .map_err(|e| anyhow!("Picture {} could not be uploaded: {e:#}", i + 1))?;
            blobs.push(blob);
        }
        let record = build_post_record(draft, &text, &facets, &blobs, time::now_secs());
        let did = self.did()?;
        let out: super::lexicon::RecordRef = self.client.procedure(
            "com.atproto.repo.createRecord",
            &json!({"repo": did, "collection": "app.bsky.feed.post", "record": record}),
        )?;
        if out.uri.is_empty() {
            bail!("The server did not return the new post.");
        }
        Ok(PostRef {
            uri: out.uri,
            cid: out.cid,
        })
    }

    fn post_url(&self, post: &Post) -> Option<String> {
        super::web_url(&post.uri, &post.author.handle)
    }

    fn profile_url(&self, handle: &str) -> Option<String> {
        Some(format!("https://bsky.app/profile/{handle}"))
    }

    fn sign_out(&self) {
        self.client.sign_out();
    }

    fn session_expired(&self) -> bool {
        self.client.is_expired()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atproto::session::{MemoryStore, Session, TokenStore};
    use crate::http::mock::MockHttp;
    use crate::model::{DraftImage, ReplyRefs};

    const DID: &str = "did:plc:abcdefghijklmnopqrstuvwx";

    fn backend(http: &Arc<MockHttp>) -> (AtprotoBackend, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::default());
        let s = Session {
            did: DID.into(),
            handle: "me.test".into(),
            access_jwt: "acc".into(),
            refresh_jwt: "ref".into(),
            pds: "https://pds.test".into(),
        };
        store.save(&s).unwrap();
        let client = AtpClient::with_session(http.clone(), store.clone(), s);
        (AtprotoBackend::new(Arc::new(client)), store)
    }

    fn pref(v: Value) -> String {
        json!({"preferences": [{"$type": "app.bsky.actor.defs#adultContentPref", "enabled": false}, v]}).to_string()
    }

    #[test]
    fn like_creates_a_like_record_and_unlike_deletes_it() {
        let http = Arc::new(MockHttp::new());
        http.reply(
            200,
            r#"{"uri":"at://did:plc:abcdefghijklmnopqrstuvwx/app.bsky.feed.like/3kl","cid":"c"}"#,
        )
        .reply(200, "{}");
        let (b, _) = backend(&http);
        let uri = b
            .like(&PostRef {
                uri: "at://did:plc:other/app.bsky.feed.post/1".into(),
                cid: "bafy".into(),
            })
            .unwrap();
        b.unlike(&uri).unwrap();
        let reqs = http.requests();
        let body = reqs[0].json_body().unwrap();
        assert!(reqs[0].url.ends_with("com.atproto.repo.createRecord"));
        assert_eq!(body["repo"], DID);
        assert_eq!(body["collection"], "app.bsky.feed.like");
        assert_eq!(body["record"]["$type"], "app.bsky.feed.like");
        assert_eq!(body["record"]["subject"]["cid"], "bafy");
        assert!(body["record"]["createdAt"].as_str().unwrap().ends_with('Z'));
        let del = reqs[1].json_body().unwrap();
        assert!(reqs[1].url.ends_with("com.atproto.repo.deleteRecord"));
        assert_eq!(del["rkey"], "3kl");
        assert_eq!(del["collection"], "app.bsky.feed.like");
    }

    #[test]
    fn delete_refuses_foreign_or_wrong_records() {
        let http = Arc::new(MockHttp::new());
        let (b, _) = backend(&http);
        assert!(
            b.unlike("at://did:plc:someoneelse/app.bsky.feed.like/1")
                .is_err()
        );
        assert!(
            b.unlike(&format!("at://{DID}/app.bsky.feed.post/1"))
                .is_err(),
            "a post is not a like"
        );
        assert!(b.unfollow("garbage").is_err());
        assert!(http.requests().is_empty());
    }

    #[test]
    fn repost_and_follow_records() {
        let http = Arc::new(MockHttp::new());
        let rec = |c: &str| format!(r#"{{"uri":"at://{DID}/{c}/1","cid":"c"}}"#);
        http.reply(200, &rec("app.bsky.feed.repost"))
            .reply(200, &rec("app.bsky.graph.follow"));
        let (b, _) = backend(&http);
        b.repost(&PostRef {
            uri: "at://x/app.bsky.feed.post/1".into(),
            cid: "k".into(),
        })
        .unwrap();
        b.follow("did:plc:target").unwrap();
        let reqs = http.requests();
        assert_eq!(
            reqs[0].json_body().unwrap()["collection"],
            "app.bsky.feed.repost"
        );
        let f = reqs[1].json_body().unwrap();
        assert_eq!(f["collection"], "app.bsky.graph.follow");
        assert_eq!(f["record"]["subject"], "did:plc:target");
    }

    #[test]
    fn writes_need_an_account() {
        let http = Arc::new(MockHttp::new());
        let b = AtprotoBackend::guest(http.clone());
        assert!(b.like(&PostRef::default()).is_err());
        assert!(b.account().is_none());
        assert!(http.requests().is_empty());
    }

    #[test]
    fn draft_limits() {
        let d = |t: &str| Draft {
            text: t.into(),
            ..Default::default()
        };
        assert!(validate_draft(&d("   ")).is_err());
        assert_eq!(validate_draft(&d("  hi  ")).unwrap(), "hi");
        assert!(validate_draft(&d(&"a".repeat(300))).is_ok());
        assert!(validate_draft(&d(&"a".repeat(301))).is_err());
        // 300 family emoji are 300 graphemes even though they are thousands of bytes.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        assert!(validate_draft(&d(&family.repeat(300))).is_ok());
        let img = DraftImage {
            data: vec![1],
            mime: "image/png".into(),
            alt: String::new(),
            width: 1,
            height: 1,
        };
        let five = Draft {
            images: vec![img.clone(); 5],
            ..Default::default()
        };
        assert!(validate_draft(&five).is_err());
        let only_image = Draft {
            images: vec![img],
            ..Default::default()
        };
        assert!(validate_draft(&only_image).is_ok());
    }

    #[test]
    fn create_post_resolves_mentions_uploads_images_and_builds_the_record() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, r#"{"did":"did:plc:friend"}"#) // resolveHandle friend.test
            .reply(400, r#"{"error":"InvalidRequest","message":"Unable to resolve handle"}"#) // ghost.test
            .reply(200, r#"{"blob":{"$type":"blob","ref":{"$link":"bafkimg"},"mimeType":"image/jpeg","size":3}}"#)
            .reply(200, &format!(r#"{{"uri":"at://{DID}/app.bsky.feed.post/3kpost","cid":"bafypost"}}"#));
        let (b, _) = backend(&http);
        let draft = Draft {
            text: "hi @friend.test and @ghost.test see https://example.com/x #rust".into(),
            images: vec![DraftImage {
                data: vec![1, 2, 3],
                mime: "image/jpeg".into(),
                alt: "a cat".into(),
                width: 640,
                height: 480,
            }],
            reply: Some(ReplyRefs {
                root: PostRef {
                    uri: "at://r/app.bsky.feed.post/1".into(),
                    cid: "rc".into(),
                },
                parent: PostRef {
                    uri: "at://p/app.bsky.feed.post/2".into(),
                    cid: "pc".into(),
                },
            }),
            quote: None,
        };
        let r = b.create_post(&draft).unwrap();
        assert_eq!(r.uri, format!("at://{DID}/app.bsky.feed.post/3kpost"));
        let reqs = http.requests();
        assert_eq!(reqs.len(), 4);
        assert!(reqs[0].url.contains("resolveHandle?handle=friend.test"));
        assert!(reqs[2].url.ends_with("com.atproto.repo.uploadBlob"));
        let post = reqs[3].json_body().unwrap();
        assert_eq!(post["collection"], "app.bsky.feed.post");
        let rec = &post["record"];
        assert_eq!(rec["text"], draft.text);
        let facets = rec["facets"].as_array().unwrap();
        // The unresolvable mention is plain text; mention, link and tag remain.
        let types: Vec<_> = facets
            .iter()
            .map(|f| f["features"][0]["$type"].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            vec![
                "app.bsky.richtext.facet#mention",
                "app.bsky.richtext.facet#link",
                "app.bsky.richtext.facet#tag"
            ]
        );
        assert_eq!(facets[0]["features"][0]["did"], "did:plc:friend");
        assert_eq!(facets[0]["index"]["byteStart"], 3);
        assert_eq!(facets[0]["index"]["byteEnd"], 15);
        assert_eq!(rec["reply"]["root"]["cid"], "rc");
        assert_eq!(rec["embed"]["$type"], "app.bsky.embed.images");
        assert_eq!(rec["embed"]["images"][0]["alt"], "a cat");
        assert_eq!(rec["embed"]["images"][0]["aspectRatio"]["width"], 640);
        assert_eq!(
            rec["embed"]["images"][0]["image"]["ref"]["$link"],
            "bafkimg"
        );
    }

    #[test]
    fn quote_with_images_uses_record_with_media() {
        let img = DraftImage {
            data: vec![1],
            mime: "image/png".into(),
            alt: String::new(),
            width: 0,
            height: 0,
        };
        let blob = json!({"$type": "blob"});
        let d = Draft {
            text: "x".into(),
            images: vec![img],
            quote: Some(PostRef {
                uri: "at://q/app.bsky.feed.post/1".into(),
                cid: "qc".into(),
            }),
            ..Default::default()
        };
        let rec = build_post_record(&d, "x", &[], std::slice::from_ref(&blob), 0);
        assert_eq!(rec["embed"]["$type"], "app.bsky.embed.recordWithMedia");
        assert_eq!(rec["embed"]["record"]["record"]["cid"], "qc");
        assert_eq!(rec["embed"]["media"]["images"][0]["image"], blob);
        // No size known: no aspectRatio key (the lexicon rejects zeros).
        assert!(
            rec["embed"]["media"]["images"][0]
                .get("aspectRatio")
                .is_none()
        );

        let only_quote = Draft {
            images: vec![],
            ..d
        };
        let rec = build_post_record(&only_quote, "x", &[], &[], 0);
        assert_eq!(rec["embed"]["$type"], "app.bsky.embed.record");
        assert!(rec.get("facets").is_none());
        assert_eq!(rec["createdAt"], "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn feeds_use_saved_preferences_pinned_first_with_titles() {
        let http = Arc::new(MockHttp::new());
        http.reply(
            200,
            &pref(json!({"$type": "app.bsky.actor.defs#savedFeedsPrefV2", "items": [
                {"id": "1", "type": "feed", "value": "at://did:plc:g/app.bsky.feed.generator/cats", "pinned": false},
                {"id": "2", "type": "timeline", "value": "following", "pinned": true},
                {"id": "3", "type": "feed", "value": DISCOVER_URI, "pinned": true},
                {"id": "4", "type": "list", "value": "at://did:plc:g/app.bsky.graph.list/friends", "pinned": true},
                {"id": "5", "type": "mystery", "value": "x", "pinned": true}
            ]})),
        )
        .reply(
            200,
            &format!(r#"{{"feeds":[{{"uri":"{DISCOVER_URI}","displayName":"Discover"}},{{"uri":"at://did:plc:g/app.bsky.feed.generator/cats","displayName":"Cat Pics"}}]}}"#),
        )
        .reply(200, r#"{"list":{"name":"Friends"}}"#);
        let (b, _) = backend(&http);
        let feeds = b.feeds().unwrap();
        let titles: Vec<_> = feeds.iter().map(|f| (f.title.as_str(), f.pinned)).collect();
        assert_eq!(
            titles,
            vec![
                ("Following", true),
                ("Discover", true),
                ("Friends", true),
                ("Cat Pics", false)
            ]
        );
        assert_eq!(feeds[0].kind, FeedKind::Timeline);
        // Titles come from one batched getFeedGenerators call with repeated `feeds` params.
        let url = &http.requests()[1].url;
        assert_eq!(url.matches("feeds=").count(), 2, "{url}");
    }

    #[test]
    fn empty_preferences_fall_back_to_following_and_discover() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, r#"{"preferences":[]}"#);
        let (b, _) = backend(&http);
        let feeds = b.feeds().unwrap();
        assert_eq!(feeds.len(), 2);
        assert_eq!(feeds[0].kind, FeedKind::Timeline);
        assert_eq!(feeds[1].title, "Discover");
    }

    #[test]
    fn legacy_saved_feeds_preference() {
        let http = Arc::new(MockHttp::new());
        http.reply(
            200,
            &pref(json!({"$type": "app.bsky.actor.defs#savedFeedsPref",
            "pinned": [DISCOVER_URI], "saved": ["at://did:plc:g/app.bsky.feed.generator/x"]})),
        )
        .reply(200, r#"{"feeds":[]}"#);
        let (b, _) = backend(&http);
        let feeds = b.feeds().unwrap();
        assert_eq!(feeds.len(), 3);
        assert_eq!(feeds[0].kind, FeedKind::Timeline);
        // Unknown titles fall back to the record key.
        assert_eq!(feeds[2].title, "x");
        assert!(!feeds[2].pinned);
    }

    #[test]
    fn guests_get_discover_only_without_any_request() {
        let http = Arc::new(MockHttp::new());
        let b = AtprotoBackend::guest(http.clone());
        let feeds = b.feeds().unwrap();
        assert_eq!(feeds.len(), 1);
        assert_eq!(feeds[0].kind, FeedKind::Generator(DISCOVER_URI.into()));
        assert!(http.requests().is_empty());
    }

    #[test]
    fn feed_requests_use_the_right_endpoint_and_cursor() {
        let http = Arc::new(MockHttp::new());
        for _ in 0..3 {
            http.reply(200, r#"{"feed":[],"cursor":"c2"}"#);
        }
        let (b, _) = backend(&http);
        let p = b.feed(&FeedRef::timeline(), Some("c1")).unwrap();
        assert_eq!(p.cursor.as_deref(), Some("c2"));
        b.feed(
            &FeedRef {
                kind: FeedKind::Generator(DISCOVER_URI.into()),
                title: String::new(),
                pinned: true,
            },
            None,
        )
        .unwrap();
        b.author_feed("bsky.app", AuthorFilter::Media, None)
            .unwrap();
        let reqs = http.requests();
        assert!(
            reqs[0]
                .url
                .contains("app.bsky.feed.getTimeline?limit=30&cursor=c1")
        );
        assert!(reqs[1].url.contains(
            "app.bsky.feed.getFeed?feed=at%3A%2F%2Fdid%3Aplc%3Az72i7hdynmk6r22z27h6tvur"
        ));
        assert!(reqs[2].url.contains("filter=posts_with_media"));
    }

    #[test]
    fn notification_previews_are_fetched_for_likes() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, &json!({"notifications": [
            {"uri": "at://a/app.bsky.feed.like/1", "author": {"did": "did:plc:a", "handle": "a.test"},
             "reason": "like", "reasonSubject": "at://me/app.bsky.feed.post/9", "record": {}, "isRead": false,
             "indexedAt": "2026-12-01T10:00:00Z"},
            {"uri": "at://b/app.bsky.feed.post/2", "author": {"did": "did:plc:b", "handle": "b.test"},
             "reason": "reply", "record": {"text": "nice"}, "isRead": true, "indexedAt": "2026-12-01T09:00:00Z"}
        ], "cursor": "n2"}).to_string())
        .reply(200, &json!({"posts": [{"uri": "at://me/app.bsky.feed.post/9", "cid": "c",
            "author": {"did": "did:plc:me", "handle": "me.test"}, "record": {"text": "my post text"}}]}).to_string());
        let (b, _) = backend(&http);
        let page = b.notifications(None).unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].preview.as_deref(), Some("my post text"));
        assert_eq!(page.items[1].preview.as_deref(), Some("nice"));
        assert!(!page.items[0].read && page.items[1].read);
        assert_eq!(page.cursor.as_deref(), Some("n2"));
        // A failed preview lookup does not fail the page.
        http.reply(200, &json!({"notifications": [
            {"uri": "at://a/app.bsky.feed.like/1", "author": {"did": "did:plc:a", "handle": "a.test"},
             "reason": "like", "reasonSubject": "at://me/app.bsky.feed.post/9", "record": {}, "indexedAt": "2026-12-01T10:00:00Z"}]}).to_string())
        .reply(500, "{}");
        assert_eq!(b.notifications(None).unwrap().items[0].preview, None);
    }

    #[test]
    fn thread_not_found_is_an_error() {
        let http = Arc::new(MockHttp::new());
        http.reply(
            200,
            r##"{"thread":{"$type":"app.bsky.feed.defs#notFoundPost","uri":"at://x"}}"##,
        );
        let (b, _) = backend(&http);
        let e = b.thread("at://x/app.bsky.feed.post/1").unwrap_err();
        assert!(e.to_string().contains("deleted"));
    }

    #[test]
    fn mark_seen_and_unread_count() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, r#"{"count": 5}"#).reply(200, "{}");
        let (b, _) = backend(&http);
        assert_eq!(b.unread_count().unwrap(), 5);
        b.mark_notifications_seen().unwrap();
        let body = http.requests()[1].json_body().unwrap();
        assert!(body["seenAt"].as_str().unwrap().ends_with('Z'));
    }
}
