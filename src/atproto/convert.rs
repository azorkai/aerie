//! Lexicon views -> [`crate::model`].

use serde_json::Value;

use super::lexicon::{
    Actor, EmbedView, FeedPage, FeedReason, FeedViewPost, Label, NotificationView, PostView,
    RecordKind, ReplyNode, ThreadNode, ThreadViewPost, ViewImage, ViewRecord,
};
use crate::model::{
    Author, Embed, ExternalCard, Facet, FacetKind, FeedItem, Image, NotifKind, Notification, Page,
    Post, PostRef, Profile, Quote, QuotedPost, Reason, ReplyRefs, Thread, ThreadEntry, ThreadReply,
    VideoEmbed,
};
use crate::time;

/// Replies deeper than this are not shown (the thread view only needs a short tail).
const MAX_REPLY_DEPTH: u8 = 4;

pub fn author(a: &Actor) -> Author {
    Author {
        id: a.did.clone(),
        handle: a.handle.clone(),
        display_name: a.display_name.clone().unwrap_or_default(),
        avatar: a.avatar.clone().filter(|s| !s.is_empty()),
    }
}

pub fn profile(a: &Actor) -> Profile {
    let viewer = a.viewer.as_ref();
    Profile {
        id: a.did.clone(),
        handle: a.handle.clone(),
        display_name: a.display_name.clone().unwrap_or_default(),
        description: a.description.clone().unwrap_or_default(),
        avatar: a.avatar.clone().filter(|s| !s.is_empty()),
        banner: a.banner.clone().filter(|s| !s.is_empty()),
        followers: a.followers_count.unwrap_or(0),
        follows: a.follows_count.unwrap_or(0),
        posts: a.posts_count.unwrap_or(0),
        following: viewer.and_then(|v| v.following.clone()),
        followed_by: viewer.is_some_and(|v| v.followed_by.is_some()),
        labels: labels(&a.labels),
    }
}

fn labels(l: &[Label]) -> Vec<String> {
    l.iter().filter(|l| !l.neg).map(|l| l.val.clone()).collect()
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn aspect(a: &Option<super::lexicon::AspectRatio>) -> Option<(u32, u32)> {
    a.as_ref()
        .filter(|a| a.width > 0 && a.height > 0)
        .map(|a| (a.width, a.height))
}

/// Facets from a post record's `facets` array. Unknown feature types are skipped; a facet with
/// several features uses the first one we understand.
pub fn facets(record: &Value) -> Vec<Facet> {
    let Some(arr) = record.get("facets").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|f| {
            let idx = f.get("index")?;
            let start = idx.get("byteStart")?.as_u64()? as usize;
            let end = idx.get("byteEnd")?.as_u64()? as usize;
            let kind = f.get("features")?.as_array()?.iter().find_map(|feat| {
                match str_of(feat, "$type") {
                    "app.bsky.richtext.facet#mention" => Some(FacetKind::Mention {
                        id: str_of(feat, "did").to_string(),
                    }),
                    "app.bsky.richtext.facet#link" => Some(FacetKind::Link {
                        uri: str_of(feat, "uri").to_string(),
                    }),
                    "app.bsky.richtext.facet#tag" => Some(FacetKind::Tag {
                        tag: str_of(feat, "tag").to_string(),
                    }),
                    _ => None,
                }
            })?;
            Some(Facet { start, end, kind })
        })
        .collect()
}

fn image(i: &ViewImage) -> Image {
    Image {
        thumb: i.thumb.clone(),
        full: if i.fullsize.is_empty() {
            i.thumb.clone()
        } else {
            i.fullsize.clone()
        },
        alt: i.alt.clone(),
        aspect: aspect(&i.aspect_ratio),
    }
}

fn quote_of(k: &RecordKind) -> Quote {
    match k {
        RecordKind::Record(r) => Quote::Post(Box::new(quoted_post(r))),
        RecordKind::NotFound => Quote::Unavailable("This post was deleted".into()),
        RecordKind::Blocked => Quote::Unavailable("Blocked post".into()),
        RecordKind::Detached => Quote::Unavailable("The author removed this quote".into()),
        RecordKind::Generator(g) => Quote::Other(format!("Feed: {}", g.display_name)),
        RecordKind::List(l) => Quote::Other(format!("List: {}", l.name)),
        RecordKind::Unknown => Quote::Unavailable("Unsupported quoted content".into()),
    }
}

fn quoted_post(r: &ViewRecord) -> QuotedPost {
    let media = r
        .embeds
        .iter()
        .find_map(|e| match e {
            EmbedView::Images(i) => Some(i.images.iter().map(image).collect::<Vec<_>>()),
            EmbedView::RecordWithMedia(m) => match &*m.media {
                EmbedView::Images(i) => Some(i.images.iter().map(image).collect()),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or_default();
    QuotedPost {
        uri: r.uri.clone(),
        cid: r.cid.clone(),
        author: author(&r.author),
        text: str_of(&r.value, "text").to_string(),
        facets: facets(&r.value),
        created_at: time::parse_rfc3339(str_of(&r.value, "createdAt")).unwrap_or(0),
        media,
        labels: labels(&r.labels),
    }
}

pub fn embed(e: &EmbedView) -> Embed {
    match e {
        EmbedView::Images(i) => Embed::Images(i.images.iter().take(4).map(image).collect()),
        EmbedView::External(x) => Embed::External(ExternalCard {
            uri: x.external.uri.clone(),
            title: x.external.title.clone(),
            description: x.external.description.clone(),
            thumb: x.external.thumb.clone().filter(|s| !s.is_empty()),
        }),
        EmbedView::Video(v) => Embed::Video(VideoEmbed {
            thumbnail: v.thumbnail.clone().filter(|s| !s.is_empty()),
            alt: v.alt.clone().unwrap_or_default(),
            aspect: aspect(&v.aspect_ratio),
        }),
        EmbedView::Record(r) => Embed::Quote(quote_of(&r.record)),
        EmbedView::RecordWithMedia(m) => {
            Embed::QuoteWithMedia(quote_of(&m.record.record), Box::new(embed(&m.media)))
        }
        EmbedView::Unknown => Embed::None,
    }
}

fn post_ref(v: &Value) -> PostRef {
    PostRef {
        uri: str_of(v, "uri").to_string(),
        cid: str_of(v, "cid").to_string(),
    }
}

fn reply_refs(record: &Value) -> Option<ReplyRefs> {
    let r = record.get("reply")?;
    let root = post_ref(r.get("root")?);
    let parent = post_ref(r.get("parent")?);
    (!root.uri.is_empty() && !parent.uri.is_empty()).then_some(ReplyRefs { root, parent })
}

pub fn post(p: &PostView) -> Post {
    let viewer = p.viewer.as_ref();
    Post {
        uri: p.uri.clone(),
        cid: p.cid.clone(),
        author: author(&p.author),
        text: str_of(&p.record, "text").to_string(),
        facets: facets(&p.record),
        created_at: time::parse_rfc3339(str_of(&p.record, "createdAt")).unwrap_or(0),
        embed: p.embed.as_ref().map(embed).unwrap_or_default(),
        reply_count: p.reply_count.unwrap_or(0),
        repost_count: p.repost_count.unwrap_or(0),
        like_count: p.like_count.unwrap_or(0),
        quote_count: p.quote_count.unwrap_or(0),
        like: viewer.and_then(|v| v.like.clone()),
        repost: viewer.and_then(|v| v.repost.clone()),
        labels: labels(&p.labels),
        reply_to: reply_refs(&p.record),
    }
}

pub fn feed_item(f: &FeedViewPost) -> FeedItem {
    let reason = match &f.reason {
        Some(FeedReason::Repost { by }) => Some(Reason::Repost(author(by))),
        Some(FeedReason::Pin) => Some(Reason::Pinned),
        _ => None,
    };
    let reply_parent = match f.reply.as_ref().map(|r| &r.parent) {
        Some(ReplyNode::Post(p)) => Some(author(&p.author)),
        _ => None,
    };
    FeedItem {
        post: post(&f.post),
        reason,
        reply_parent,
    }
}

/// Converts a feed response; entries that do not parse are skipped (and logged) so a single odd
/// post never blanks the timeline.
pub fn feed_page(page: FeedPage) -> Page<FeedItem> {
    let items = page
        .feed
        .into_iter()
        .filter_map(|v| match serde_json::from_value::<FeedViewPost>(v) {
            Ok(f) => Some(feed_item(&f)),
            Err(e) => {
                log::debug!("skipping unreadable feed entry: {e}");
                None
            }
        })
        .collect();
    Page {
        items,
        cursor: page.cursor.filter(|c| !c.is_empty()),
    }
}

/// Plain posts (search results, `getPosts`).
pub fn posts(values: Vec<Value>) -> Vec<Post> {
    values
        .into_iter()
        .filter_map(|v| match serde_json::from_value::<PostView>(v) {
            Ok(p) => Some(post(&p)),
            Err(e) => {
                log::debug!("skipping unreadable post: {e}");
                None
            }
        })
        .collect()
}

fn thread_entry(n: &ThreadNode) -> ThreadEntry {
    match n {
        ThreadNode::Post(t) => ThreadEntry::Post(Box::new(post(&t.post))),
        ThreadNode::NotFound => ThreadEntry::Unavailable("This post was deleted".into()),
        ThreadNode::Blocked => ThreadEntry::Unavailable("Blocked post".into()),
        ThreadNode::Unknown => ThreadEntry::Unavailable("Unavailable post".into()),
    }
}

fn collect_replies(nodes: &[ThreadNode], depth: u8, out: &mut Vec<ThreadReply>) {
    if depth > MAX_REPLY_DEPTH {
        return;
    }
    for n in nodes {
        out.push(ThreadReply {
            entry: thread_entry(n),
            depth,
        });
        if let ThreadNode::Post(t) = n {
            collect_replies(&t.replies, depth + 1, out);
        }
    }
}

pub fn thread(t: &ThreadViewPost) -> Thread {
    let mut ancestors = Vec::new();
    let mut cur = t.parent.as_ref();
    while let Some(node) = cur {
        ancestors.push(thread_entry(node));
        cur = match node {
            ThreadNode::Post(p) => p.parent.as_ref(),
            _ => None,
        };
    }
    ancestors.reverse();
    let mut replies = Vec::new();
    collect_replies(&t.replies, 1, &mut replies);
    Thread {
        ancestors,
        focus: post(&t.post),
        replies,
    }
}

pub fn notification(n: &NotificationView) -> Notification {
    let kind = match n.reason.as_str() {
        "like" => NotifKind::Like,
        "repost" => NotifKind::Repost,
        "follow" => NotifKind::Follow,
        "mention" => NotifKind::Mention,
        "reply" => NotifKind::Reply,
        "quote" => NotifKind::Quote,
        "starterpack-joined" => NotifKind::Other("joined with your starter pack".into()),
        "verified" => NotifKind::Other("verified you".into()),
        "like-via-repost" => NotifKind::Like,
        "repost-via-repost" => NotifKind::Repost,
        other => NotifKind::Other(other.to_string()),
    };
    let own_text = match kind {
        NotifKind::Mention | NotifKind::Reply | NotifKind::Quote => {
            Some(str_of(&n.record, "text").to_string()).filter(|t| !t.is_empty())
        }
        _ => None,
    };
    // For replies, mentions and quotes the notification record is the post itself; for likes and
    // reposts the subject is the post that was liked / reposted.
    let subject_uri = match kind {
        NotifKind::Mention | NotifKind::Reply | NotifKind::Quote => Some(n.uri.clone()),
        NotifKind::Like | NotifKind::Repost => n.reason_subject.clone(),
        _ => None,
    };
    Notification {
        id: n.uri.clone(),
        author: author(&n.author),
        kind,
        subject_uri,
        preview: own_text,
        created_at: time::parse_rfc3339(&n.indexed_at).unwrap_or(0),
        read: n.is_read,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn actor(handle: &str) -> Value {
        json!({"did": format!("did:plc:{handle}"), "handle": handle, "displayName": handle.to_uppercase(),
               "avatar": "https://cdn.example/a.jpg", "labels": []})
    }

    fn post_json(handle: &str, text: &str) -> Value {
        json!({
            "uri": format!("at://did:plc:{handle}/app.bsky.feed.post/1"), "cid": "bafy1",
            "author": actor(handle),
            "record": {"$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-11-28T17:58:10.156Z",
                       "facets": [
                         {"index": {"byteStart": 3, "byteEnd": 9}, "features": [{"$type": "app.bsky.richtext.facet#link", "uri": "https://example.com"}]},
                         {"index": {"byteStart": 0, "byteEnd": 2}, "features": [{"$type": "app.bsky.richtext.facet#unknown"}]}
                       ]},
            "replyCount": 1, "repostCount": 2, "likeCount": 3, "quoteCount": 4,
            "viewer": {"like": "at://me/app.bsky.feed.like/9"},
            "labels": [{"val": "porn"}, {"val": "ignored", "neg": true}]
        })
    }

    fn parse_post(v: Value) -> Post {
        post(&serde_json::from_value::<PostView>(v).unwrap())
    }

    #[test]
    fn basic_post_fields() {
        let p = parse_post(post_json("alice.test", "hi example.com"));
        assert_eq!(p.author.handle, "alice.test");
        assert_eq!(p.author.name(), "ALICE.TEST");
        assert_eq!(
            (p.reply_count, p.repost_count, p.like_count, p.quote_count),
            (1, 2, 3, 4)
        );
        assert_eq!(p.like.as_deref(), Some("at://me/app.bsky.feed.like/9"));
        assert!(p.repost.is_none());
        assert_eq!(p.labels, vec!["porn".to_string()]);
        assert_eq!(
            p.created_at,
            time::parse_rfc3339("2026-11-28T17:58:10Z").unwrap()
        );
        // Only the facet we understand survives.
        assert_eq!(p.facets.len(), 1);
        assert_eq!(
            p.facets[0].kind,
            FacetKind::Link {
                uri: "https://example.com".into()
            }
        );
    }

    #[test]
    fn reply_refs_from_record() {
        let mut v = post_json("bob.test", "yo");
        v["record"]["reply"] = json!({
            "root": {"uri": "at://r", "cid": "rc"}, "parent": {"uri": "at://p", "cid": "pc"}});
        let p = parse_post(v);
        let r = p.reply_to.unwrap();
        assert_eq!(
            (r.root.uri.as_str(), r.parent.cid.as_str()),
            ("at://r", "pc")
        );
    }

    #[test]
    fn embeds_images_external_video() {
        let mut v = post_json("a.test", "x");
        v["embed"] = json!({"$type": "app.bsky.embed.images#view", "images": [
            {"thumb": "t1", "fullsize": "f1", "alt": "one", "aspectRatio": {"width": 4, "height": 3}},
            {"thumb": "t2", "fullsize": "f2", "alt": ""},
            {"thumb": "t3", "fullsize": "f3", "alt": ""}, {"thumb": "t4", "fullsize": "f4", "alt": ""},
            {"thumb": "t5", "fullsize": "f5", "alt": ""}]});
        let p = parse_post(v.clone());
        let Embed::Images(imgs) = &p.embed else {
            panic!("{:?}", p.embed)
        };
        assert_eq!(imgs.len(), 4, "capped at four");
        assert_eq!(imgs[0].aspect, Some((4, 3)));
        assert_eq!(imgs[1].aspect, None);

        v["embed"] = json!({"$type": "app.bsky.embed.external#view",
            "external": {"uri": "https://e.com", "title": "T", "description": "D", "thumb": ""}});
        let Embed::External(c) = parse_post(v.clone()).embed else {
            panic!()
        };
        assert_eq!((c.title.as_str(), c.thumb), ("T", None));

        v["embed"] = json!({"$type": "app.bsky.embed.video#view", "cid": "c", "playlist": "p",
            "thumbnail": "https://thumb", "aspectRatio": {"width": 16, "height": 9}});
        let Embed::Video(vid) = parse_post(v.clone()).embed else {
            panic!()
        };
        assert_eq!(vid.thumbnail.as_deref(), Some("https://thumb"));
        assert_eq!(vid.aspect, Some((16, 9)));

        v["embed"] = json!({"$type": "app.bsky.embed.somethingNew#view"});
        assert_eq!(parse_post(v).embed, Embed::None);
    }

    #[test]
    fn quote_embeds() {
        let mut v = post_json("a.test", "quoting");
        v["embed"] = json!({"$type": "app.bsky.embed.record#view", "record": {
            "$type": "app.bsky.embed.record#viewRecord", "uri": "at://q", "cid": "qc",
            "author": actor("q.test"), "value": {"text": "quoted text", "createdAt": "2026-11-01T00:00:00Z"},
            "embeds": [{"$type": "app.bsky.embed.images#view", "images": [{"thumb": "qt", "fullsize": "qf", "alt": "a"}]}]}});
        let Embed::Quote(Quote::Post(q)) = parse_post(v.clone()).embed else {
            panic!()
        };
        assert_eq!(q.text, "quoted text");
        assert_eq!(q.media.len(), 1);
        assert_eq!(q.author.handle, "q.test");

        v["embed"] = json!({"$type": "app.bsky.embed.record#view",
            "record": {"$type": "app.bsky.embed.record#viewNotFound", "uri": "at://x"}});
        assert!(matches!(
            parse_post(v.clone()).embed,
            Embed::Quote(Quote::Unavailable(_))
        ));
        v["embed"] = json!({"$type": "app.bsky.embed.record#view",
            "record": {"$type": "app.bsky.feed.defs#generatorView", "displayName": "Cats"}});
        assert_eq!(
            parse_post(v.clone()).embed,
            Embed::Quote(Quote::Other("Feed: Cats".into()))
        );
        v["embed"] = json!({"$type": "app.bsky.embed.record#view",
            "record": {"$type": "app.bsky.brandNew#thing"}});
        assert!(matches!(
            parse_post(v).embed,
            Embed::Quote(Quote::Unavailable(_))
        ));
    }

    #[test]
    fn quote_with_media() {
        let mut v = post_json("a.test", "qm");
        v["embed"] = json!({"$type": "app.bsky.embed.recordWithMedia#view",
            "record": {"record": {"$type": "app.bsky.embed.record#viewNotFound"}},
            "media": {"$type": "app.bsky.embed.images#view", "images": [{"thumb": "t", "fullsize": "f", "alt": ""}]}});
        let Embed::QuoteWithMedia(q, media) = parse_post(v).embed else {
            panic!()
        };
        assert!(matches!(q, Quote::Unavailable(_)));
        assert!(matches!(*media, Embed::Images(_)));
    }

    #[test]
    fn feed_items_repost_and_reply_context() {
        let page: FeedPage = serde_json::from_value(json!({
            "cursor": "next",
            "feed": [
              {"post": post_json("a.test", "one"), "reason": {"$type": "app.bsky.feed.defs#reasonRepost", "by": actor("rep.test")}},
              {"post": post_json("b.test", "two"),
               "reply": {"root": {"$type": "app.bsky.feed.defs#postView", "uri": "at://r", "cid": "c", "author": actor("root.test"), "record": {}},
                         "parent": {"$type": "app.bsky.feed.defs#postView", "uri": "at://p", "cid": "c", "author": actor("par.test"), "record": {}}}},
              {"post": 5},
              {"post": post_json("c.test", "three"), "reason": {"$type": "app.bsky.feed.defs#reasonPin"}}
            ]})).unwrap();
        let page = feed_page(page);
        assert_eq!(page.cursor.as_deref(), Some("next"));
        // The malformed entry is skipped, the rest survive.
        assert_eq!(page.items.len(), 3);
        assert!(matches!(&page.items[0].reason, Some(Reason::Repost(b)) if b.handle == "rep.test"));
        assert_eq!(
            page.items[1].reply_parent.as_ref().unwrap().handle,
            "par.test"
        );
        assert_eq!(page.items[2].reason, Some(Reason::Pinned));
    }

    #[test]
    fn thread_ancestors_and_flattened_replies() {
        let node = |h: &str, replies: Value, parent: Value| json!({"$type": "app.bsky.feed.defs#threadViewPost", "post": post_json(h, h), "replies": replies, "parent": parent});
        let root = node("root.test", json!([]), Value::Null);
        let mid = node("mid.test", json!([]), root);
        let r2 = node("r2.test", json!([]), Value::Null);
        let r1 = node("r1.test", json!([r2]), Value::Null);
        let r3 = json!({"$type": "app.bsky.feed.defs#blockedPost", "uri": "at://x"});
        let focus = node("focus.test", json!([r1, r3]), mid);
        let t: ThreadNode = serde_json::from_value(focus).unwrap();
        let ThreadNode::Post(t) = t else { panic!() };
        let model = thread(&t);
        assert_eq!(model.focus.author.handle, "focus.test");
        let anc: Vec<_> = model
            .ancestors
            .iter()
            .map(|e| match e {
                ThreadEntry::Post(p) => p.author.handle.clone(),
                ThreadEntry::Unavailable(s) => s.clone(),
            })
            .collect();
        assert_eq!(anc, vec!["root.test", "mid.test"]);
        let depths: Vec<u8> = model.replies.iter().map(|r| r.depth).collect();
        assert_eq!(depths, vec![1, 2, 1]);
        assert!(matches!(
            model.replies[2].entry,
            ThreadEntry::Unavailable(_)
        ));
    }

    #[test]
    fn missing_parent_is_shown_as_unavailable() {
        let t: ThreadNode = serde_json::from_value(json!({
            "$type": "app.bsky.feed.defs#threadViewPost", "post": post_json("f.test", "f"),
            "parent": {"$type": "app.bsky.feed.defs#notFoundPost", "uri": "at://gone"}}))
        .unwrap();
        let ThreadNode::Post(t) = t else { panic!() };
        let m = thread(&t);
        assert_eq!(m.ancestors.len(), 1);
        assert!(matches!(m.ancestors[0], ThreadEntry::Unavailable(_)));
    }

    #[test]
    fn notification_kinds_and_previews() {
        let n = |reason: &str, subject: Option<&str>| NotificationView {
            uri: "at://n/1".into(),
            author: serde_json::from_value(actor("who.test")).unwrap(),
            reason: reason.into(),
            reason_subject: subject.map(Into::into),
            record: json!({"text": "reply body"}),
            is_read: false,
            indexed_at: "2026-12-01T10:00:00Z".into(),
        };
        let like = notification(&n("like", Some("at://mine/1")));
        assert_eq!(like.kind, NotifKind::Like);
        assert_eq!(like.subject_uri.as_deref(), Some("at://mine/1"));
        assert_eq!(like.preview, None);
        let reply = notification(&n("reply", Some("at://mine/1")));
        assert_eq!(reply.subject_uri.as_deref(), Some("at://n/1"));
        assert_eq!(reply.preview.as_deref(), Some("reply body"));
        assert_eq!(notification(&n("follow", None)).kind, NotifKind::Follow);
        assert_eq!(
            notification(&n("brand-new-reason", None)).kind,
            NotifKind::Other("brand-new-reason".into())
        );
        assert!(!reply.read);
    }

    #[test]
    fn profile_counts_and_follow_state() {
        let a: Actor = serde_json::from_value(json!({
            "did": "did:plc:p", "handle": "p.test", "displayName": "P", "description": "bio",
            "followersCount": 10, "followsCount": 5, "postsCount": 7, "banner": "https://b",
            "viewer": {"following": "at://me/app.bsky.graph.follow/1", "followedBy": "at://p/app.bsky.graph.follow/2"}}))
            .unwrap();
        let p = profile(&a);
        assert_eq!((p.followers, p.follows, p.posts), (10, 5, 7));
        assert_eq!(
            p.following.as_deref(),
            Some("at://me/app.bsky.graph.follow/1")
        );
        assert!(p.followed_by);
        assert_eq!(p.banner.as_deref(), Some("https://b"));
    }
}
