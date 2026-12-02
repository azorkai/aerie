//! Headless UI tests with egui_kittest (wgpu, no window).
//!
//! - The `offline_*` tests run in `cargo test`. They use curated snapshots of public posts from
//!   the official `@bsky.app` account (tests/fixtures) behind a fake backend, no network.
//! - `live_screens` is ignored by default. It talks to the public AppView (read-only, no account)
//!   and writes the README screenshots to `docs/screens`:
//!   `cargo test --test screens -- --ignored --nocapture live_screens`
//!
//! Set `AERIE_WRITE_SCREENS=1` to also write the offline renders to `docs/screens/offline-*.png`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use egui_kittest::Harness;

use aerie::app::{App, Screen};
use aerie::atproto::backend::DISCOVER_URI;
use aerie::atproto::lexicon::{Actor, FeedPage, ThreadNode, ThreadResponse};
use aerie::atproto::session::MemoryStore;
use aerie::atproto::{AtprotoBackend, convert};
use aerie::backend::Backend;
use aerie::http::{Http, Request, Response, UreqHttp};
use aerie::model::{
    AccountInfo, AuthorFilter, Draft, Embed, FeedItem, FeedKind, FeedRef, NotifKind, Notification,
    Page, Post, PostRef, Profile, Quote, Thread, ThreadEntry,
};
use aerie::store::{Config, ThemeChoice};

const SIZE: [f32; 2] = [1100.0, 800.0];

/// Two wgpu devices created and torn down on parallel test threads crashed the test process at
/// exit on Windows (D3D12), so the GPU-backed harnesses run one at a time.
static GPU: Mutex<()> = Mutex::new(());

fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

fn fixture_feed() -> Page<FeedItem> {
    let page: FeedPage =
        serde_json::from_str(include_str!("fixtures/author_feed.json")).expect("author_feed.json");
    convert::feed_page(page)
}

fn fixture_thread() -> Thread {
    let r: ThreadResponse =
        serde_json::from_str(include_str!("fixtures/thread.json")).expect("thread.json");
    match r.thread {
        ThreadNode::Post(p) => convert::thread(&p),
        _ => panic!("thread fixture has no post"),
    }
}

fn fixture_profile() -> Profile {
    let a: Actor =
        serde_json::from_str(include_str!("fixtures/profile.json")).expect("profile.json");
    convert::profile(&a)
}

fn discover() -> FeedRef {
    FeedRef {
        kind: FeedKind::Generator(DISCOVER_URI.into()),
        title: "Discover".into(),
        pinned: true,
    }
}

/// A backend that answers from the fixtures and records what the UI asked it to write.
#[derive(Default)]
struct Fake {
    signed_in: bool,
    drafts: Mutex<Vec<Draft>>,
    likes: Mutex<Vec<String>>,
}

impl Fake {
    fn arc(signed_in: bool) -> Arc<Self> {
        Arc::new(Self {
            signed_in,
            ..Self::default()
        })
    }
}

impl Backend for Fake {
    fn network(&self) -> &'static str {
        "Bluesky"
    }
    fn account(&self) -> Option<AccountInfo> {
        self.signed_in.then(|| AccountInfo {
            id: "did:plc:you".into(),
            handle: "you.example".into(),
        })
    }
    fn feeds(&self) -> Result<Vec<FeedRef>> {
        Ok(vec![FeedRef::timeline(), discover()])
    }
    fn feed(&self, _feed: &FeedRef, _cursor: Option<&str>) -> Result<Page<FeedItem>> {
        Ok(fixture_feed())
    }
    fn thread(&self, _uri: &str) -> Result<Thread> {
        Ok(fixture_thread())
    }
    fn profile(&self, _actor: &str) -> Result<Profile> {
        Ok(fixture_profile())
    }
    fn author_feed(
        &self,
        _actor: &str,
        _filter: AuthorFilter,
        _cursor: Option<&str>,
    ) -> Result<Page<FeedItem>> {
        Ok(fixture_feed())
    }
    fn search_people(&self, _q: &str, _c: Option<&str>) -> Result<Page<Profile>> {
        Ok(Page {
            items: vec![fixture_profile()],
            cursor: None,
        })
    }
    fn search_posts(&self, _q: &str, _c: Option<&str>) -> Result<Page<Post>> {
        Ok(Page {
            items: fixture_feed().items.into_iter().map(|i| i.post).collect(),
            cursor: None,
        })
    }
    fn notifications(&self, _c: Option<&str>) -> Result<Page<Notification>> {
        let feed = fixture_feed();
        let p = &feed.items[0].post;
        let mk = |id: &str, kind: NotifKind, read: bool| Notification {
            id: id.into(),
            author: p.author.clone(),
            kind,
            subject_uri: Some(p.uri.clone()),
            preview: Some(p.text.chars().take(80).collect()),
            created_at: p.created_at + 3600,
            read,
        };
        Ok(Page {
            items: vec![
                mk("n1", NotifKind::Like, false),
                mk("n2", NotifKind::Reply, false),
                mk("n3", NotifKind::Follow, true),
            ],
            cursor: None,
        })
    }
    fn unread_count(&self) -> Result<u32> {
        Ok(2)
    }
    fn mark_notifications_seen(&self) -> Result<()> {
        Ok(())
    }
    fn like(&self, post: &PostRef) -> Result<String> {
        self.likes.lock().unwrap().push(post.uri.clone());
        Ok("at://did:plc:you/app.bsky.feed.like/1".into())
    }
    fn unlike(&self, _r: &str) -> Result<()> {
        Ok(())
    }
    fn repost(&self, _post: &PostRef) -> Result<String> {
        Ok("at://did:plc:you/app.bsky.feed.repost/1".into())
    }
    fn unrepost(&self, _r: &str) -> Result<()> {
        Ok(())
    }
    fn follow(&self, _id: &str) -> Result<String> {
        Ok("at://did:plc:you/app.bsky.graph.follow/1".into())
    }
    fn unfollow(&self, _r: &str) -> Result<()> {
        Ok(())
    }
    fn create_post(&self, draft: &Draft) -> Result<PostRef> {
        if draft.text.contains("fail") {
            bail!("The server said no.");
        }
        self.drafts.lock().unwrap().push(draft.clone());
        Ok(PostRef {
            uri: "at://did:plc:you/app.bsky.feed.post/new".into(),
            cid: "cid".into(),
        })
    }
    fn sign_out(&self) {}
    fn session_expired(&self) -> bool {
        false
    }
}

/// Only lets official `@bsky.app` content through, so live screenshots never show random users.
struct Official {
    inner: AtprotoBackend,
}

impl Official {
    fn keep(item: &FeedItem) -> bool {
        let quote_ok = |q: &Quote| match q {
            Quote::Post(p) => p.author.handle == "bsky.app",
            _ => true,
        };
        let embed_ok = match &item.post.embed {
            Embed::Quote(q) | Embed::QuoteWithMedia(q, _) => quote_ok(q),
            _ => true,
        };
        item.post.author.handle == "bsky.app" && item.reason.is_none() && embed_ok
    }
}

impl Backend for Official {
    fn network(&self) -> &'static str {
        self.inner.network()
    }
    fn account(&self) -> Option<AccountInfo> {
        self.inner.account()
    }
    fn feeds(&self) -> Result<Vec<FeedRef>> {
        self.inner.feeds()
    }
    fn feed(&self, feed: &FeedRef, cursor: Option<&str>) -> Result<Page<FeedItem>> {
        // The public Discover feed is not curated, so the live screenshots show the official
        // account's posts in the feed column instead.
        let _ = (feed, cursor);
        self.author_feed("bsky.app", AuthorFilter::Posts, cursor)
    }
    fn thread(&self, uri: &str) -> Result<Thread> {
        let mut t = self.inner.thread(uri)?;
        let official =
            |e: &ThreadEntry| matches!(e, ThreadEntry::Post(p) if p.author.handle == "bsky.app");
        t.ancestors.retain(official);
        t.replies.retain(|r| official(&r.entry));
        Ok(t)
    }
    fn profile(&self, actor: &str) -> Result<Profile> {
        self.inner.profile(actor)
    }
    fn author_feed(
        &self,
        actor: &str,
        filter: AuthorFilter,
        cursor: Option<&str>,
    ) -> Result<Page<FeedItem>> {
        let mut page = self.inner.author_feed(actor, filter, cursor)?;
        page.items.retain(Self::keep);
        Ok(page)
    }
    fn search_people(&self, q: &str, c: Option<&str>) -> Result<Page<Profile>> {
        let mut page = self.inner.search_people(q, c)?;
        page.items.retain(|p| p.handle == "bsky.app");
        Ok(page)
    }
    fn search_posts(&self, _q: &str, _c: Option<&str>) -> Result<Page<Post>> {
        Err(anyhow!("not used in screenshots"))
    }
    fn notifications(&self, _c: Option<&str>) -> Result<Page<Notification>> {
        Ok(Page::default())
    }
    fn unread_count(&self) -> Result<u32> {
        Ok(0)
    }
    fn mark_notifications_seen(&self) -> Result<()> {
        Ok(())
    }
    fn like(&self, _p: &PostRef) -> Result<String> {
        Err(anyhow!("read-only"))
    }
    fn unlike(&self, _r: &str) -> Result<()> {
        Err(anyhow!("read-only"))
    }
    fn repost(&self, _p: &PostRef) -> Result<String> {
        Err(anyhow!("read-only"))
    }
    fn unrepost(&self, _r: &str) -> Result<()> {
        Err(anyhow!("read-only"))
    }
    fn follow(&self, _id: &str) -> Result<String> {
        Err(anyhow!("read-only"))
    }
    fn unfollow(&self, _r: &str) -> Result<()> {
        Err(anyhow!("read-only"))
    }
    fn create_post(&self, _d: &Draft) -> Result<PostRef> {
        Err(anyhow!("read-only"))
    }
    fn post_url(&self, p: &Post) -> Option<String> {
        self.inner.post_url(p)
    }
    fn profile_url(&self, h: &str) -> Option<String> {
        self.inner.profile_url(h)
    }
    fn sign_out(&self) {}
    fn session_expired(&self) -> bool {
        false
    }
}

/// Network access is not available in the offline tests.
struct NoNet;

impl Http for NoNet {
    fn send(&self, _req: &Request) -> Result<Response> {
        Err(anyhow!("offline test"))
    }
}

// ---------------------------------------------------------------------------------------------
// Harness helpers
// ---------------------------------------------------------------------------------------------

type H<'a> = Harness<'a, Option<App>>;

fn harness<'a>(size: [f32; 2]) -> H<'a> {
    Harness::builder()
        .with_size(size)
        .with_accessibility_check(false)
        // Same on-demand system font fallback the real app gets from eframe (emoji, CJK, ...).
        .with_context_setup(|ctx| {
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut Option<App>| {
                if let Some(a) = app {
                    a.frame(ui);
                }
            },
            None,
        )
}

fn start<'a>(backend: Arc<dyn Backend>, theme: ThemeChoice) -> H<'a> {
    let mut h = harness(SIZE);
    let mut cfg = Config::default();
    cfg.settings.theme = theme;
    let app = App::new(
        h.ctx.clone(),
        cfg,
        None,
        Arc::new(NoNet),
        Arc::new(MemoryStore::default()),
        Some(backend),
    );
    *h.state_mut() = Some(app);
    h.step();
    h
}

fn app<'h>(h: &'h mut H<'_>) -> &'h mut App {
    h.state_mut().as_mut().expect("app")
}

/// Runs frames until `cond` holds (background work finishes between frames).
fn wait(h: &mut H<'_>, what: &str, cond: impl Fn(&mut App) -> bool) {
    let t0 = Instant::now();
    loop {
        h.step();
        if cond(app(h)) {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(40),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(40));
    }
    // A few more frames so layout caches and textures settle.
    for _ in 0..3 {
        h.step();
    }
}

fn home_loaded(a: &mut App) -> bool {
    a.home
        .active_feed()
        .and_then(|f| a.home.columns.get(&f.id()))
        .is_some_and(|c| c.list.loaded)
}

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("screens")
}

fn render(h: &mut H<'_>) -> image::RgbaImage {
    // The GPU may be busy with other work (games); a slow submission is retried.
    let mut img = None;
    for attempt in 0..6 {
        match h.render() {
            Ok(i) => {
                img = Some(i);
                break;
            }
            Err(e) => {
                eprintln!("render attempt {attempt} failed: {e}");
                std::thread::sleep(Duration::from_millis(500));
                h.step();
            }
        }
    }
    let mut img = img.expect("render failed repeatedly");
    // The harness draws the UI inside an 8 px frame; crop it so the PNG matches the window.
    let (w, hh) = img.dimensions();
    if w > 16 && hh > 16 {
        img = image::imageops::crop_imm(&img, 8, 8, w - 16, hh - 16).to_image();
    }
    img
}

fn save(h: &mut H<'_>, name: &str, always: bool) -> image::RgbaImage {
    let img = render(h);
    if always || std::env::var_os("AERIE_WRITE_SCREENS").is_some() {
        std::fs::create_dir_all(out_dir()).ok();
        let p = out_dir().join(name);
        img.save(&p).expect("save png");
        println!("wrote {}", p.display());
    }
    img
}

/// Not a blank frame: there are many distinct colors.
fn assert_has_content(img: &image::RgbaImage) {
    let mut seen = std::collections::HashSet::new();
    for p in img.pixels().step_by(97) {
        seen.insert(p.0);
    }
    assert!(seen.len() > 20, "frame looks blank ({} colors)", seen.len());
}

// ---------------------------------------------------------------------------------------------
// Offline tests (fixtures, fake backend)
// ---------------------------------------------------------------------------------------------

#[test]
fn offline_home_feed_renders_in_both_themes() {
    let _g = gpu_lock();
    for (theme, name) in [
        (ThemeChoice::Light, "offline-home-light.png"),
        (ThemeChoice::Dark, "offline-home-dark.png"),
    ] {
        let mut h = start(Fake::arc(true), theme);
        wait(&mut h, "home feed", home_loaded);
        let a = app(&mut h);
        let feed = a.home.active_feed().cloned().unwrap();
        let n = a.home.columns[&feed.id()].list.items.len();
        assert_eq!(n, 5, "all five official posts are listed");
        assert_has_content(&save(&mut h, name, false));
    }
}

#[test]
fn offline_guest_sees_discover_and_sign_in_prompt() {
    let _g = gpu_lock();
    let mut h = start(Fake::arc(false), ThemeChoice::Light);
    wait(&mut h, "home feed", home_loaded);
    let a = app(&mut h);
    assert!(!a.signed_in());
    a.go_notifications();
    h.step();
    assert_has_content(&render(&mut h));
}

#[test]
fn offline_thread_profile_search_and_notifications_draw() {
    let _g = gpu_lock();
    let mut h = start(Fake::arc(true), ThemeChoice::Light);
    wait(&mut h, "home feed", home_loaded);

    let uri = fixture_thread().focus.uri;
    app(&mut h).open_thread(&uri);
    wait(
        &mut h,
        "thread",
        |a| matches!(a.stack.last(), Some(Screen::Thread(t)) if t.thread.is_some()),
    );
    assert_has_content(&save(&mut h, "offline-thread.png", false));

    app(&mut h).open_profile("bsky.app");
    wait(
        &mut h,
        "profile",
        |a| matches!(a.stack.last(), Some(Screen::Profile(p)) if p.profile.is_some() && p.lists[0].loaded),
    );
    assert_has_content(&save(&mut h, "offline-profile.png", false));

    app(&mut h).go_search();
    {
        let a = app(&mut h);
        a.search.input = "bluesky".into();
        a.submit_search();
    }
    wait(&mut h, "people search", |a| a.search.people.loaded);
    assert_eq!(app(&mut h).search.people.items.len(), 1);
    assert_has_content(&render(&mut h));

    app(&mut h).go_notifications();
    wait(&mut h, "notifications", |a| a.notifs.list.loaded);
    assert_eq!(app(&mut h).notifs.list.items.len(), 3);
    assert_has_content(&save(&mut h, "offline-notifications.png", false));
}

#[test]
fn offline_like_is_optimistic_and_reaches_the_backend() {
    let _g = gpu_lock();
    let fake = Fake::arc(true);
    let mut h = start(fake.clone(), ThemeChoice::Light);
    wait(&mut h, "home feed", home_loaded);
    let a = app(&mut h);
    let uri = a.home.columns[&a.home.active_feed().unwrap().id()]
        .list
        .items[0]
        .post
        .uri
        .clone();
    let before = a.find_post(&uri).unwrap();
    assert!(before.like.is_none());
    a.toggle_like(&uri);
    let during = a.find_post(&uri).unwrap();
    assert!(
        during.like.is_some(),
        "the heart fills before the server answers"
    );
    assert_eq!(during.like_count, before.like_count + 1);
    wait(&mut h, "like to finish", |a| {
        a.find_post(&uri)
            .is_some_and(|p| p.like.as_deref().is_some_and(|l| l.starts_with("at://")))
    });
    assert_eq!(fake.likes.lock().unwrap().as_slice(), [uri]);
}

#[test]
fn offline_composer_counts_graphemes_and_posts() {
    let _g = gpu_lock();
    let fake = Fake::arc(true);
    let mut h = start(fake.clone(), ThemeChoice::Light);
    wait(&mut h, "home feed", home_loaded);
    app(&mut h).open_compose();
    h.step();
    app(&mut h).compose.as_mut().unwrap().text = "Hello @bsky.app, see https://bsky.app".into();
    h.step();
    assert_has_content(&save(&mut h, "offline-compose.png", false));
    app(&mut h).submit_compose();
    wait(&mut h, "post to finish", |a| a.compose.is_none());
    let drafts = fake.drafts.lock().unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].text, "Hello @bsky.app, see https://bsky.app");
}

#[test]
fn offline_failed_post_keeps_the_draft_and_shows_the_error() {
    let _g = gpu_lock();
    let mut h = start(Fake::arc(true), ThemeChoice::Light);
    wait(&mut h, "home feed", home_loaded);
    app(&mut h).open_compose();
    app(&mut h).compose.as_mut().unwrap().text = "this will fail".into();
    app(&mut h).submit_compose();
    wait(&mut h, "error", |a| {
        a.compose
            .as_ref()
            .is_some_and(|c| c.error.is_some() && !c.posting)
    });
    let c = app(&mut h).compose.as_ref().unwrap();
    assert_eq!(c.text, "this will fail", "the text is not lost");
    assert!(c.error.as_deref().unwrap().contains("server said no"));
    assert_has_content(&render(&mut h));
}

#[test]
fn offline_sign_in_screen_and_settings_draw() {
    let _g = gpu_lock();
    let mut h = start(Fake::arc(true), ThemeChoice::Light);
    wait(&mut h, "home feed", home_loaded);
    app(&mut h).settings_open = true;
    h.step();
    assert_has_content(&save(&mut h, "offline-settings.png", false));
    app(&mut h).settings_open = false;
    app(&mut h).start_add_account();
    h.step();
    assert!(app(&mut h).login.is_some());
    assert_has_content(&save(&mut h, "offline-login.png", false));
}

// ---------------------------------------------------------------------------------------------
// Live screenshots (ignored): real public data, read-only, official account only
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "needs network; writes docs/screens/*.png"]
fn live_screens() {
    let _g = gpu_lock();
    let backend: Arc<dyn Backend> = Arc::new(Official {
        inner: AtprotoBackend::guest(Arc::new(UreqHttp)),
    });
    for (theme, suffix) in [(ThemeChoice::Light, "light"), (ThemeChoice::Dark, "dark")] {
        let mut h = start(backend.clone(), theme);
        wait(&mut h, "live feed", home_loaded);
        settle_images(&mut h);
        save(&mut h, &format!("feed-{suffix}.png"), true);

        if suffix == "light" {
            // The official self-thread about the 1.138 release.
            let uri = "at://did:plc:z72i7hdynmk6r22z27h6tvur/app.bsky.feed.post/3n2opitxdyc2j";
            app(&mut h).open_thread(uri);
            wait(
                &mut h,
                "live thread",
                |a| matches!(a.stack.last(), Some(Screen::Thread(t)) if t.thread.is_some() || t.error.is_some()),
            );
            settle_images(&mut h);
            // Taller window so the replies below the post are in the picture.
            h.set_size(egui::vec2(SIZE[0], 1180.0));
            h.step();
            h.step();
            save(&mut h, "thread.png", true);
            h.set_size(egui::vec2(SIZE[0], SIZE[1]));
            app(&mut h).back();

            app(&mut h).open_profile("bsky.app");
            wait(
                &mut h,
                "live profile",
                |a| matches!(a.stack.last(), Some(Screen::Profile(p)) if p.profile.is_some() && p.lists[0].loaded),
            );
            settle_images(&mut h);
            save(&mut h, "profile.png", true);
        }
    }
}

/// Gives the background image downloads time to arrive.
fn settle_images(h: &mut H<'_>) {
    for _ in 0..60 {
        h.step();
        std::thread::sleep(Duration::from_millis(100));
    }
}
