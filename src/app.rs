//! Application state: navigation, background requests and optimistic updates.
//!
//! The UI (`crate::ui`) only reads this state and calls the methods below. Network work runs on
//! the [`crate::net`] pool through the [`Backend`] trait; results come back as [`Event`]s over a
//! channel and are applied in [`App::pump`] at the start of every frame.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::atproto::client::{describe, needs_auth_factor};
use crate::atproto::session::{KeyringStore, TokenStore};
use crate::atproto::{AtpClient, AtprotoBackend};
use crate::backend::Backend;
use crate::http::{Http, UreqHttp};
use crate::images::ImageCache;
use crate::media::{self, Prepared};
use crate::model::{
    AccountInfo, Author, AuthorFilter, Draft, DraftImage, FeedItem, FeedRef, Image, Notification,
    PENDING, Page, Post, PostRef, Profile, ReplyRefs, Thread, ThreadEntry,
};
use crate::net;
use crate::store::{self, AccountEntry, Config, ThemeChoice};
use crate::time;

const NEW_POSTS_EVERY: Duration = Duration::from_secs(75);
const UNREAD_EVERY: Duration = Duration::from_secs(60);
const MAX_COMPOSE_IMAGES: usize = 4;
/// Textures kept alive at once, and their total decoded size.
const MAX_TEXTURES: usize = 200;
const MAX_TEXTURE_BYTES: usize = 128 * 1024 * 1024;

fn err(e: anyhow::Error) -> String {
    describe(&e)
}

// ---------------------------------------------------------------------------------------------
// Lists
// ---------------------------------------------------------------------------------------------

pub trait Keyed {
    fn key(&self) -> String;
}

impl Keyed for FeedItem {
    fn key(&self) -> String {
        FeedItem::key(self)
    }
}
impl Keyed for Post {
    fn key(&self) -> String {
        self.uri.clone()
    }
}
impl Keyed for Profile {
    fn key(&self) -> String {
        self.id.clone()
    }
}
impl Keyed for Notification {
    fn key(&self) -> String {
        self.id.clone()
    }
}

/// A cursor-paged list that loads in the background.
pub struct Listing<T> {
    pub items: Vec<T>,
    pub cursor: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    /// At least one page arrived.
    pub loaded: bool,
    /// The server has no more pages.
    pub end: bool,
    req: u64,
}

impl<T> Default for Listing<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            cursor: None,
            loading: false,
            error: None,
            loaded: false,
            end: false,
            req: 0,
        }
    }
}

impl<T: Keyed> Listing<T> {
    /// Marks a request as started. Returns the cursor to send (`None` inside = first page), or
    /// `None` when nothing should be requested.
    pub fn start(&mut self, reset: bool, req: u64) -> Option<Option<String>> {
        if !reset && (self.loading || self.end) {
            return None;
        }
        self.req = req;
        self.loading = true;
        self.error = None;
        Some(if reset { None } else { self.cursor.clone() })
    }

    pub fn owns(&self, req: u64) -> bool {
        self.req == req
    }

    pub fn finish(&mut self, append: bool, result: Result<Page<T>, String>) {
        self.loading = false;
        match result {
            Ok(page) => {
                self.loaded = true;
                self.cursor = page.cursor.filter(|c| !c.is_empty());
                self.end = self.cursor.is_none();
                if append {
                    let seen: HashSet<String> = self.items.iter().map(Keyed::key).collect();
                    let before = self.items.len();
                    self.items
                        .extend(page.items.into_iter().filter(|i| !seen.contains(&i.key())));
                    if self.items.len() == before {
                        // A page of repeats: stop instead of asking for the same page forever.
                        self.end = true;
                    }
                } else {
                    self.items = page.items;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Screens
// ---------------------------------------------------------------------------------------------

pub struct Column {
    pub list: Listing<FeedItem>,
    /// Posts newer than the first one shown (from the periodic check).
    pub new_count: Option<usize>,
    /// There are more new posts than the page the check looked at.
    pub new_more: bool,
    pub checked: Instant,
    pub scroll_top: bool,
}

impl Default for Column {
    fn default() -> Self {
        Self {
            list: Listing::default(),
            new_count: None,
            new_more: false,
            checked: Instant::now(),
            scroll_top: false,
        }
    }
}

#[derive(Default)]
pub struct HomeState {
    pub feeds: Vec<FeedRef>,
    pub feeds_loading: bool,
    pub feeds_error: Option<String>,
    feeds_req: u64,
    pub active: usize,
    pub columns: HashMap<String, Column>,
}

impl HomeState {
    pub fn active_feed(&self) -> Option<&FeedRef> {
        self.feeds.get(self.active)
    }
}

pub struct ThreadView {
    pub uri: String,
    pub thread: Option<Thread>,
    pub loading: bool,
    pub error: Option<String>,
    req: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchMode {
    People,
    Posts,
}

pub struct SearchState {
    /// Text box content.
    pub input: String,
    /// The query the lists below belong to.
    pub query: String,
    pub mode: SearchMode,
    pub people: Listing<Profile>,
    pub posts: Listing<Post>,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            input: String::new(),
            query: String::new(),
            mode: SearchMode::People,
            people: Listing::default(),
            posts: Listing::default(),
        }
    }
}

pub struct NotifState {
    pub list: Listing<Notification>,
    pub unread: u32,
    checked: Instant,
}

pub struct ProfileView {
    pub actor: String,
    pub profile: Option<Profile>,
    pub error: Option<String>,
    pub loading: bool,
    pub filter: AuthorFilter,
    /// Posts, replies, media (see [`filter_index`]).
    pub lists: [Listing<FeedItem>; 3],
    req: u64,
}

pub fn filter_index(f: AuthorFilter) -> usize {
    match f {
        AuthorFilter::Posts => 0,
        AuthorFilter::Replies => 1,
        AuthorFilter::Media => 2,
    }
}

pub enum Screen {
    Home,
    Search,
    Notifications,
    Thread(ThreadView),
    Profile(ProfileView),
}

// ---------------------------------------------------------------------------------------------
// Dialog state
// ---------------------------------------------------------------------------------------------

pub struct Toast {
    pub text: String,
    pub error: bool,
    until: Instant,
}

pub struct Viewer {
    pub images: Vec<Image>,
    pub index: usize,
}

#[derive(Default)]
pub struct Login {
    pub identifier: String,
    pub password: String,
    pub server: String,
    pub code: String,
    pub need_code: bool,
    pub show_server: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// Shown when there is nothing to go back to: offers "browse without an account".
    pub first_run: bool,
}

pub struct ComposeImage {
    pub prepared: Prepared,
    pub alt: String,
    pub thumb: Option<egui::TextureHandle>,
}

/// What a draft answers or quotes, for the header line of the composer.
#[derive(Clone)]
pub struct PostContext {
    pub author: Author,
    pub text: String,
}

pub struct Compose {
    pub id: u64,
    pub text: String,
    pub images: Vec<ComposeImage>,
    pub preparing: usize,
    pub reply: Option<(ReplyRefs, PostContext)>,
    pub quote: Option<(PostRef, PostContext)>,
    pub posting: bool,
    pub error: Option<String>,
    pub focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rel {
    Like,
    Repost,
}

pub struct SignInError {
    pub need_code: bool,
    pub message: String,
}

/// Messages from worker threads; short-lived, so the size spread does not matter.
#[allow(clippy::large_enum_variant)]
enum Event {
    Feeds {
        req: u64,
        result: Result<Vec<FeedRef>, String>,
    },
    FeedItems {
        req: u64,
        append: bool,
        result: Result<Page<FeedItem>, String>,
    },
    NewCheck {
        id: String,
        keys: Vec<String>,
    },
    Thread {
        req: u64,
        result: Result<Thread, String>,
    },
    Profile {
        req: u64,
        result: Result<Profile, String>,
    },
    People {
        req: u64,
        append: bool,
        result: Result<Page<Profile>, String>,
    },
    Posts {
        req: u64,
        append: bool,
        result: Result<Page<Post>, String>,
    },
    Notifs {
        req: u64,
        append: bool,
        result: Result<Page<Notification>, String>,
    },
    Unread(Result<u32, String>),
    Created {
        uri: String,
        rel: Rel,
        result: Result<String, String>,
    },
    Deleted {
        uri: String,
        rel: Rel,
        record: String,
        result: Result<(), String>,
    },
    Followed {
        id: String,
        result: Result<String, String>,
    },
    Unfollowed {
        id: String,
        record: String,
        result: Result<(), String>,
    },
    Posted {
        compose: u64,
        reply_parent: Option<String>,
        result: Result<PostRef, String>,
    },
    Attached {
        compose: u64,
        result: Result<(Prepared, egui::ColorImage), String>,
    },
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Picked(Vec<PathBuf>),
    SignedIn(Result<Arc<AtpClient>, SignInError>),
}

// ---------------------------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------------------------

pub struct App {
    pub ctx: egui::Context,
    pub cfg: Config,
    cfg_path: Option<PathBuf>,
    http: Arc<dyn Http>,
    tokens: Arc<dyn TokenStore>,
    pub backend: Arc<dyn Backend>,
    pub account: Option<AccountInfo>,
    /// The saved session was rejected: sign in again.
    pub expired: bool,

    pub images: ImageCache,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    req_seq: u64,
    pub now: i64,

    pub stack: Vec<Screen>,
    pub home: HomeState,
    pub search: SearchState,
    pub notifs: NotifState,

    pub compose: Option<Compose>,
    pub login: Option<Login>,
    pub viewer: Option<Viewer>,
    pub settings_open: bool,
    pub toasts: Vec<Toast>,
    /// Posts the user chose to show despite a content warning.
    pub revealed: HashSet<String>,
    /// Measured card heights (width, height) so off-screen cards are not laid out again.
    pub heights: HashMap<String, (f32, f32)>,
}

impl App {
    /// `backend` is `None` for the real app: the saved account is restored from the OS keychain,
    /// or the sign-in screen is shown.
    pub fn new(
        ctx: egui::Context,
        cfg: Config,
        cfg_path: Option<PathBuf>,
        http: Arc<dyn Http>,
        tokens: Arc<dyn TokenStore>,
        backend: Option<Arc<dyn Backend>>,
    ) -> Self {
        let (tx, rx) = channel();
        let images = ImageCache::new(ctx.clone(), MAX_TEXTURES).with_byte_limit(MAX_TEXTURE_BYTES);
        let guest: Arc<dyn Backend> = Arc::new(AtprotoBackend::guest(http.clone()));
        let mut app = App {
            ctx,
            cfg,
            cfg_path,
            http,
            tokens,
            backend: guest,
            account: None,
            expired: false,
            images,
            tx,
            rx,
            req_seq: 0,
            now: time::now_secs(),
            stack: vec![Screen::Home],
            home: HomeState::default(),
            search: SearchState::default(),
            notifs: NotifState {
                list: Listing::default(),
                unread: 0,
                checked: Instant::now(),
            },
            compose: None,
            login: None,
            viewer: None,
            settings_open: false,
            toasts: Vec::new(),
            revealed: HashSet::new(),
            heights: HashMap::new(),
        };
        crate::ui::theme::apply(&app.ctx, app.cfg.settings.theme);
        match backend {
            Some(b) => app.set_backend(b),
            None => app.restore_account(),
        }
        app
    }

    /// The real app: OS keychain, real network, config in the user's config dir.
    pub fn new_real(ctx: egui::Context) -> Self {
        let path = store::config_path();
        let cfg = path.as_deref().map(store::load_from).unwrap_or_default();
        App::new(
            ctx,
            cfg,
            path,
            Arc::new(UreqHttp),
            Arc::new(KeyringStore),
            None,
        )
    }

    fn restore_account(&mut self) {
        if let Some(entry) = self.cfg.active_account().cloned() {
            match self.tokens.load(&entry.did) {
                Ok(Some(session)) => {
                    let client =
                        AtpClient::with_session(self.http.clone(), self.tokens.clone(), session);
                    self.set_backend(Arc::new(AtprotoBackend::new(Arc::new(client))));
                    return;
                }
                Ok(None) => log::warn!("no saved session for {}", entry.handle),
                Err(e) => log::warn!("keychain: {e:#}"),
            }
            // Account known, secrets gone: ask for the app password again.
            self.set_backend(Arc::new(AtprotoBackend::guest(self.http.clone())));
            self.login = Some(Login {
                identifier: entry.handle,
                first_run: true,
                error: Some("Your saved session was not found. Sign in again.".into()),
                ..Login::default()
            });
        } else {
            self.set_backend(Arc::new(AtprotoBackend::guest(self.http.clone())));
            self.login = Some(Login {
                first_run: true,
                ..Login::default()
            });
        }
    }

    /// Swaps the network backend and starts over with empty state.
    pub fn set_backend(&mut self, backend: Arc<dyn Backend>) {
        self.account = backend.account();
        self.backend = backend;
        self.expired = false;
        self.stack = vec![Screen::Home];
        self.home = HomeState::default();
        self.search = SearchState::default();
        self.notifs = NotifState {
            list: Listing::default(),
            unread: 0,
            checked: Instant::now()
                .checked_sub(UNREAD_EVERY)
                .unwrap_or_else(Instant::now),
        };
        self.compose = None;
        self.viewer = None;
        self.revealed.clear();
        self.heights.clear();
        self.load_feeds();
    }

    fn next_req(&mut self) -> u64 {
        self.req_seq += 1;
        self.req_seq
    }

    /// Runs `f` on the network pool and wakes the UI afterwards.
    fn bg(&self, f: impl FnOnce(&dyn Backend, &Sender<Event>) + Send + 'static) {
        let backend = self.backend.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        net::spawn(move || {
            f(backend.as_ref(), &tx);
            ctx.request_repaint();
        });
    }

    pub fn signed_in(&self) -> bool {
        self.account.is_some()
    }

    pub fn save_config(&self) {
        if let Some(p) = &self.cfg_path
            && let Err(e) = store::save_to(p, &self.cfg)
        {
            log::warn!("could not save settings: {e:#}");
        }
    }

    pub fn set_theme(&mut self, t: ThemeChoice) {
        self.cfg.settings.theme = t;
        crate::ui::theme::apply(&self.ctx, t);
        self.save_config();
    }

    pub fn set_show_sensitive(&mut self, on: bool) {
        self.cfg.settings.show_sensitive = on;
        self.save_config();
    }

    // ---- toasts ----------------------------------------------------------------------------

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let secs = if error { 8 } else { 4 };
        self.toasts.push(Toast {
            text: text.into(),
            error,
            until: Instant::now() + Duration::from_secs(secs),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn fail(&mut self, e: String) {
        if self.backend.session_expired() {
            self.expired = true;
        }
        self.toast(e, true);
    }

    // ---- navigation ------------------------------------------------------------------------

    pub fn current(&self) -> &Screen {
        self.stack.last().unwrap_or(&Screen::Home)
    }

    pub fn go_root(&mut self, s: Screen) {
        self.stack.clear();
        self.stack.push(s);
        self.after_nav();
    }

    pub fn back(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    fn after_nav(&mut self) {
        if matches!(self.current(), Screen::Notifications) && self.signed_in() {
            self.load_notifications(true);
        }
    }

    pub fn go_home(&mut self) {
        self.go_root(Screen::Home);
    }

    pub fn go_search(&mut self) {
        self.go_root(Screen::Search);
    }

    pub fn go_notifications(&mut self) {
        self.go_root(Screen::Notifications);
    }

    pub fn open_thread(&mut self, uri: &str) {
        self.stack.push(Screen::Thread(ThreadView {
            uri: uri.to_string(),
            thread: None,
            loading: false,
            error: None,
            req: 0,
        }));
        self.request_thread(self.stack.len() - 1);
    }

    pub fn open_profile(&mut self, actor: &str) {
        // Already looking at this profile: nothing to do.
        if let Screen::Profile(p) = self.current()
            && (p.actor == actor || p.profile.as_ref().is_some_and(|x| x.id == actor))
        {
            return;
        }
        self.stack.push(Screen::Profile(ProfileView {
            actor: actor.to_string(),
            profile: None,
            error: None,
            loading: false,
            filter: AuthorFilter::Posts,
            lists: Default::default(),
            req: 0,
        }));
        let idx = self.stack.len() - 1;
        self.request_profile(idx);
        self.load_author(idx, AuthorFilter::Posts, true);
    }

    /// Sidebar "Profile": your own page as a new root.
    pub fn open_own_profile(&mut self) {
        if let Some(a) = self.account.clone() {
            self.stack.clear();
            self.stack.push(Screen::Home);
            self.open_profile(&a.id);
            self.stack.remove(0);
        }
    }

    pub fn open_tag(&mut self, tag: &str) {
        self.search.input = format!("#{tag}");
        self.search.mode = SearchMode::Posts;
        self.go_search();
        self.submit_search();
    }

    pub fn open_url(&mut self, url: &str) {
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            self.ctx.open_url(egui::OpenUrl::new_tab(url));
        } else {
            self.toast("Only web links can be opened.", true);
        }
    }

    pub fn open_viewer(&mut self, images: Vec<Image>, index: usize) {
        if !images.is_empty() {
            let index = index.min(images.len() - 1);
            self.viewer = Some(Viewer { images, index });
        }
    }

    /// Reloads whatever is on screen.
    pub fn refresh(&mut self) {
        let idx = self.stack.len().saturating_sub(1);
        match self.current() {
            Screen::Home => {
                if let Some(id) = self.home.active_feed().map(FeedRef::id) {
                    self.load_feed(&id, true);
                } else {
                    self.load_feeds();
                }
            }
            Screen::Notifications => self.load_notifications(true),
            Screen::Search => self.submit_search(),
            Screen::Thread(_) => self.request_thread(idx),
            Screen::Profile(p) => {
                let f = p.filter;
                self.request_profile(idx);
                self.load_author(idx, f, true);
            }
        }
    }

    // ---- feeds -----------------------------------------------------------------------------

    pub fn load_feeds(&mut self) {
        let req = self.next_req();
        self.home.feeds_req = req;
        self.home.feeds_loading = true;
        self.home.feeds_error = None;
        self.bg(move |b, tx| {
            let result = b.feeds().map_err(err);
            let _ = tx.send(Event::Feeds { req, result });
        });
    }

    pub fn select_feed(&mut self, i: usize) {
        if i >= self.home.feeds.len() {
            return;
        }
        self.home.active = i;
        let id = self.home.feeds[i].id();
        let needs_load = self
            .home
            .columns
            .get(&id)
            .is_none_or(|c| !c.list.loaded && !c.list.loading);
        if needs_load {
            self.load_feed(&id, true);
        }
    }

    pub fn load_feed(&mut self, id: &str, reset: bool) {
        let Some(feed) = self.home.feeds.iter().find(|f| f.id() == id).cloned() else {
            return;
        };
        let req = self.next_req();
        let col = self.home.columns.entry(id.to_string()).or_default();
        let Some(cursor) = col.list.start(reset, req) else {
            return;
        };
        if reset {
            col.new_count = None;
            col.new_more = false;
            col.checked = Instant::now();
        }
        self.bg(move |b, tx| {
            let result = b.feed(&feed, cursor.as_deref()).map_err(err);
            let _ = tx.send(Event::FeedItems {
                req,
                append: cursor.is_some(),
                result,
            });
        });
    }

    pub fn show_new_posts(&mut self) {
        if let Some(id) = self.home.active_feed().map(FeedRef::id) {
            self.load_feed(&id, true);
            if let Some(c) = self.home.columns.get_mut(&id) {
                c.scroll_top = true;
            }
        }
    }

    fn check_new_posts(&mut self) {
        let Some(feed) = self.home.active_feed().cloned() else {
            return;
        };
        let id = feed.id();
        let due = self.home.columns.get(&id).is_some_and(|c| {
            c.list.loaded
                && !c.list.loading
                && !c.list.items.is_empty()
                && c.checked.elapsed() >= NEW_POSTS_EVERY
        });
        if !due {
            return;
        }
        if let Some(c) = self.home.columns.get_mut(&id) {
            c.checked = Instant::now();
        }
        self.bg(move |b, tx| {
            if let Ok(page) = b.feed(&feed, None) {
                let keys = page.items.iter().map(|i| i.key()).collect();
                let _ = tx.send(Event::NewCheck { id, keys });
            }
        });
    }

    // ---- thread / profile ------------------------------------------------------------------

    fn request_thread(&mut self, idx: usize) {
        let req = self.next_req();
        let Some(Screen::Thread(t)) = self.stack.get_mut(idx) else {
            return;
        };
        t.req = req;
        t.loading = true;
        t.error = None;
        let uri = t.uri.clone();
        self.bg(move |b, tx| {
            let result = b.thread(&uri).map_err(err);
            let _ = tx.send(Event::Thread { req, result });
        });
    }

    fn request_profile(&mut self, idx: usize) {
        let req = self.next_req();
        let Some(Screen::Profile(p)) = self.stack.get_mut(idx) else {
            return;
        };
        p.req = req;
        p.loading = true;
        p.error = None;
        let actor = p.actor.clone();
        self.bg(move |b, tx| {
            let result = b.profile(&actor).map_err(err);
            let _ = tx.send(Event::Profile { req, result });
        });
    }

    pub fn load_author(&mut self, idx: usize, filter: AuthorFilter, reset: bool) {
        let req = self.next_req();
        let Some(Screen::Profile(p)) = self.stack.get_mut(idx) else {
            return;
        };
        let Some(cursor) = p.lists[filter_index(filter)].start(reset, req) else {
            return;
        };
        let actor = p.actor.clone();
        self.bg(move |b, tx| {
            let result = b
                .author_feed(&actor, filter, cursor.as_deref())
                .map_err(err);
            let _ = tx.send(Event::FeedItems {
                req,
                append: cursor.is_some(),
                result,
            });
        });
    }

    /// Switches the posts / replies / media tab of the profile on top of the stack.
    pub fn set_profile_filter(&mut self, filter: AuthorFilter) {
        let idx = self.stack.len().saturating_sub(1);
        let needs = match self.stack.get_mut(idx) {
            Some(Screen::Profile(p)) => {
                p.filter = filter;
                let l = &p.lists[filter_index(filter)];
                !l.loaded && !l.loading
            }
            _ => false,
        };
        if needs {
            self.load_author(idx, filter, true);
        }
    }

    pub fn load_more_author(&mut self) {
        let idx = self.stack.len().saturating_sub(1);
        if let Some(Screen::Profile(p)) = self.stack.get(idx) {
            let f = p.filter;
            self.load_author(idx, f, false);
        }
    }

    // ---- search ----------------------------------------------------------------------------

    pub fn submit_search(&mut self) {
        let q = self.search.input.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search.query = q;
        self.search.people = Listing::default();
        self.search.posts = Listing::default();
        match self.search.mode {
            SearchMode::People => self.load_people(true),
            SearchMode::Posts => self.load_posts(true),
        }
    }

    pub fn set_search_mode(&mut self, m: SearchMode) {
        self.search.mode = m;
        if self.search.query.is_empty() {
            return;
        }
        match m {
            SearchMode::People if !self.search.people.loaded && !self.search.people.loading => {
                self.load_people(true)
            }
            SearchMode::Posts if !self.search.posts.loaded && !self.search.posts.loading => {
                self.load_posts(true)
            }
            _ => {}
        }
    }

    pub fn load_people(&mut self, reset: bool) {
        let req = self.next_req();
        let Some(cursor) = self.search.people.start(reset, req) else {
            return;
        };
        let q = self.search.query.clone();
        self.bg(move |b, tx| {
            let result = b.search_people(&q, cursor.as_deref()).map_err(err);
            let _ = tx.send(Event::People {
                req,
                append: cursor.is_some(),
                result,
            });
        });
    }

    pub fn load_posts(&mut self, reset: bool) {
        let req = self.next_req();
        let Some(cursor) = self.search.posts.start(reset, req) else {
            return;
        };
        let q = self.search.query.clone();
        self.bg(move |b, tx| {
            let result = b.search_posts(&q, cursor.as_deref()).map_err(err);
            let _ = tx.send(Event::Posts {
                req,
                append: cursor.is_some(),
                result,
            });
        });
    }

    // ---- notifications ---------------------------------------------------------------------

    pub fn load_notifications(&mut self, reset: bool) {
        if !self.signed_in() {
            return;
        }
        let req = self.next_req();
        let Some(cursor) = self.notifs.list.start(reset, req) else {
            return;
        };
        self.bg(move |b, tx| {
            let result = b.notifications(cursor.as_deref()).map_err(err);
            let _ = tx.send(Event::Notifs {
                req,
                append: cursor.is_some(),
                result,
            });
        });
    }

    fn poll_unread(&mut self) {
        if !self.signed_in() || self.notifs.checked.elapsed() < UNREAD_EVERY {
            return;
        }
        self.notifs.checked = Instant::now();
        self.bg(|b, tx| {
            let _ = tx.send(Event::Unread(b.unread_count().map_err(err)));
        });
    }

    // ---- interactions ----------------------------------------------------------------------

    /// Runs `f` on every loaded copy of the post (a post can be in several lists at once).
    pub fn for_each_post_mut(&mut self, uri: &str, f: &mut dyn FnMut(&mut Post)) {
        let mut apply = |p: &mut Post| {
            if p.uri == uri {
                f(p);
            }
        };
        for col in self.home.columns.values_mut() {
            for it in &mut col.list.items {
                apply(&mut it.post);
            }
        }
        for p in &mut self.search.posts.items {
            apply(p);
        }
        for s in &mut self.stack {
            match s {
                Screen::Profile(v) => {
                    for l in &mut v.lists {
                        for it in &mut l.items {
                            apply(&mut it.post);
                        }
                    }
                }
                Screen::Thread(v) => {
                    if let Some(t) = &mut v.thread {
                        for e in &mut t.ancestors {
                            if let ThreadEntry::Post(p) = e {
                                apply(p);
                            }
                        }
                        apply(&mut t.focus);
                        for r in &mut t.replies {
                            if let ThreadEntry::Post(p) = &mut r.entry {
                                apply(p);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub fn find_post(&mut self, uri: &str) -> Option<Post> {
        let mut found = None;
        self.for_each_post_mut(uri, &mut |p| {
            if found.is_none() {
                found = Some(p.clone());
            }
        });
        found
    }

    fn for_each_profile_mut(&mut self, id: &str, f: &mut dyn FnMut(&mut Profile)) {
        let mut apply = |p: &mut Profile| {
            if p.id == id {
                f(p);
            }
        };
        for p in &mut self.search.people.items {
            apply(p);
        }
        for s in &mut self.stack {
            if let Screen::Profile(v) = s
                && let Some(p) = &mut v.profile
            {
                apply(p);
            }
        }
    }

    fn need_account(&mut self, what: &str) -> bool {
        if self.signed_in() {
            return true;
        }
        self.toast(format!("Sign in to {what}."), true);
        false
    }

    pub fn toggle_like(&mut self, uri: &str) {
        self.toggle(uri, Rel::Like);
    }

    pub fn toggle_repost(&mut self, uri: &str) {
        self.toggle(uri, Rel::Repost);
    }

    fn toggle(&mut self, uri: &str, rel: Rel) {
        if !self.need_account("like or repost") {
            return;
        }
        let Some(post) = self.find_post(uri) else {
            return;
        };
        let uri = uri.to_string();
        let on = match rel {
            Rel::Like => post.like.is_some(),
            Rel::Repost => post.repost.is_some(),
        };
        if !on {
            self.for_each_post_mut(&uri, &mut |p| {
                match rel {
                    Rel::Like => p.begin_like(),
                    Rel::Repost => p.begin_repost(),
                };
            });
            let target = post.post_ref();
            self.bg(move |b, tx| {
                let result = match rel {
                    Rel::Like => b.like(&target),
                    Rel::Repost => b.repost(&target),
                }
                .map_err(err);
                let _ = tx.send(Event::Created { uri, rel, result });
            });
        } else {
            let mut record = None;
            self.for_each_post_mut(&uri, &mut |p| {
                let r = match rel {
                    Rel::Like => p.begin_unlike(),
                    Rel::Repost => p.begin_unrepost(),
                };
                if record.is_none() {
                    record = r;
                }
            });
            // Still being created: ignore the tap.
            let Some(record) = record else { return };
            self.bg(move |b, tx| {
                let result = match rel {
                    Rel::Like => b.unlike(&record),
                    Rel::Repost => b.unrepost(&record),
                }
                .map_err(err);
                let _ = tx.send(Event::Deleted {
                    uri,
                    rel,
                    record,
                    result,
                });
            });
        }
    }

    pub fn toggle_follow(&mut self, id: &str) {
        if !self.need_account("follow people") {
            return;
        }
        let mut current: Option<Option<String>> = None;
        self.for_each_profile_mut(id, &mut |p| {
            if current.is_none() {
                current = Some(p.following.clone());
            }
        });
        let id = id.to_string();
        match current {
            Some(None) => {
                self.for_each_profile_mut(&id, &mut |p| {
                    p.following = Some(PENDING.into());
                    p.followers = p.followers.saturating_add(1);
                });
                let target = id.clone();
                self.bg(move |b, tx| {
                    let result = b.follow(&target).map_err(err);
                    let _ = tx.send(Event::Followed { id: target, result });
                });
            }
            Some(Some(rec)) if rec != PENDING => {
                self.for_each_profile_mut(&id, &mut |p| {
                    p.following = None;
                    p.followers = p.followers.saturating_sub(1);
                });
                self.bg(move |b, tx| {
                    let result = b.unfollow(&rec).map_err(err);
                    let _ = tx.send(Event::Unfollowed {
                        id,
                        record: rec,
                        result,
                    });
                });
            }
            _ => {}
        }
    }

    // ---- composer --------------------------------------------------------------------------

    fn new_compose(&mut self) -> Compose {
        Compose {
            id: self.next_req(),
            text: String::new(),
            images: Vec::new(),
            preparing: 0,
            reply: None,
            quote: None,
            posting: false,
            error: None,
            focus: true,
        }
    }

    pub fn open_compose(&mut self) {
        if !self.need_account("write posts") {
            return;
        }
        if self.compose.is_none() {
            self.compose = Some(self.new_compose());
        }
    }

    pub fn open_reply(&mut self, post: &Post) {
        if !self.need_account("reply") {
            return;
        }
        let mut c = self.new_compose();
        c.reply = Some((
            post.reply_target(),
            PostContext {
                author: post.author.clone(),
                text: post.text.clone(),
            },
        ));
        self.compose = Some(c);
    }

    pub fn open_quote(&mut self, post: &Post) {
        if !self.need_account("quote posts") {
            return;
        }
        let mut c = self.new_compose();
        c.quote = Some((
            post.post_ref(),
            PostContext {
                author: post.author.clone(),
                text: post.text.clone(),
            },
        ));
        self.compose = Some(c);
    }

    pub fn close_compose(&mut self) {
        self.compose = None;
    }

    pub fn compose_draft(&self) -> Option<Draft> {
        let c = self.compose.as_ref()?;
        Some(Draft {
            text: c.text.clone(),
            images: c
                .images
                .iter()
                .map(|i| DraftImage {
                    data: i.prepared.data.clone(),
                    mime: i.prepared.mime.clone(),
                    alt: i.alt.trim().to_string(),
                    width: i.prepared.width,
                    height: i.prepared.height,
                })
                .collect(),
            reply: c.reply.as_ref().map(|r| r.0.clone()),
            quote: c.quote.as_ref().map(|q| q.0.clone()),
        })
    }

    pub fn submit_compose(&mut self) {
        let Some(draft) = self.compose_draft() else {
            return;
        };
        let Some(c) = self.compose.as_mut() else {
            return;
        };
        if c.posting || c.preparing > 0 {
            return;
        }
        c.posting = true;
        c.error = None;
        let compose = c.id;
        let reply_parent = draft.reply.as_ref().map(|r| r.parent.uri.clone());
        self.bg(move |b, tx| {
            let result = b.create_post(&draft).map_err(err);
            let _ = tx.send(Event::Posted {
                compose,
                reply_parent,
                result,
            });
        });
    }

    /// Reads, shrinks and attaches pictures (up to four per post).
    pub fn attach_paths(&mut self, paths: Vec<PathBuf>) {
        let Some(c) = self.compose.as_mut() else {
            return;
        };
        let mut room = MAX_COMPOSE_IMAGES.saturating_sub(c.images.len() + c.preparing);
        if room == 0 && !paths.is_empty() {
            c.error = Some(format!(
                "A post can have at most {MAX_COMPOSE_IMAGES} pictures."
            ));
            return;
        }
        let compose = c.id;
        for path in paths {
            if room == 0 {
                break;
            }
            room -= 1;
            c.preparing += 1;
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            net::spawn(move || {
                let result = media::prepare_file(&path)
                    .and_then(|p| {
                        let thumb = crate::images::decode(&p.data, 240)?;
                        Ok((p, thumb))
                    })
                    .map_err(err);
                let _ = tx.send(Event::Attached { compose, result });
                ctx.request_repaint();
            });
        }
    }

    pub fn pick_images(&mut self) {
        #[cfg(target_os = "macos")]
        {
            let files = rfd::FileDialog::new()
                .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp"])
                .pick_files()
                .unwrap_or_default();
            self.attach_paths(files);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            let spawned = std::thread::Builder::new()
                .name("aerie-picker".into())
                .spawn(move || {
                    let _ = tx.send(Event::Picked(pick_files_blocking()));
                    ctx.request_repaint();
                });
            if spawned.is_err() {
                self.toast("Could not open the file dialog.", true);
            }
        }
    }

    // ---- accounts --------------------------------------------------------------------------

    pub fn start_add_account(&mut self) {
        self.login = Some(Login::default());
        self.settings_open = false;
    }

    pub fn reauthenticate(&mut self) {
        let handle = self.account.as_ref().map(|a| a.handle.clone());
        self.login = Some(Login {
            identifier: handle.unwrap_or_default(),
            error: Some("Your session expired. Enter an app password to continue.".into()),
            ..Login::default()
        });
    }

    pub fn cancel_login(&mut self) {
        self.login = None;
    }

    pub fn submit_login(&mut self) {
        let Some(l) = self.login.as_mut() else { return };
        if l.busy {
            return;
        }
        l.busy = true;
        l.error = None;
        let (id, pw, code, server) = (
            l.identifier.clone(),
            l.password.clone(),
            l.code.clone(),
            l.server.clone(),
        );
        let http = self.http.clone();
        let tokens = self.tokens.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        net::spawn(move || {
            let r = AtpClient::sign_in(
                http,
                tokens,
                &id,
                &pw,
                Some(code.as_str()).filter(|c| !c.is_empty()),
                Some(server.as_str()).filter(|s| !s.is_empty()),
            )
            .map(Arc::new)
            .map_err(|e| SignInError {
                need_code: needs_auth_factor(&e),
                message: describe(&e),
            });
            let _ = tx.send(Event::SignedIn(r));
            ctx.request_repaint();
        });
    }

    pub fn browse_as_guest(&mut self) {
        self.login = None;
    }

    pub fn switch_account(&mut self, did: &str) {
        if self.account.as_ref().is_some_and(|a| a.id == did) {
            return;
        }
        let Some(entry) = self.cfg.account(did).cloned() else {
            return;
        };
        match self.tokens.load(did) {
            Ok(Some(session)) => {
                let client =
                    AtpClient::with_session(self.http.clone(), self.tokens.clone(), session);
                self.cfg.active = Some(did.to_string());
                self.save_config();
                self.set_backend(Arc::new(AtprotoBackend::new(Arc::new(client))));
                self.settings_open = false;
            }
            _ => {
                self.login = Some(Login {
                    identifier: entry.handle,
                    error: Some("The saved session was not found. Sign in again.".into()),
                    ..Login::default()
                });
                self.settings_open = false;
            }
        }
    }

    /// Signs the current account out (server session + keychain) and removes it from the list.
    pub fn sign_out(&mut self) {
        let Some(acc) = self.account.clone() else {
            return;
        };
        let old = self.backend.clone();
        net::spawn(move || old.sign_out());
        self.cfg.remove_account(&acc.id);
        let _ = self.tokens.clear(&acc.id);
        self.save_config();
        self.settings_open = false;
        match self.cfg.active_account().map(|a| a.did.clone()) {
            Some(next) => self.switch_account_force(&next),
            None => {
                self.set_backend(Arc::new(AtprotoBackend::guest(self.http.clone())));
                self.login = Some(Login {
                    first_run: true,
                    ..Login::default()
                });
            }
        }
    }

    fn switch_account_force(&mut self, did: &str) {
        self.account = None;
        self.switch_account(did);
        if self.account.is_none() && self.login.is_none() {
            self.set_backend(Arc::new(AtprotoBackend::guest(self.http.clone())));
        }
    }

    // ---- per-frame work --------------------------------------------------------------------

    /// Applies finished background work. Call at the start of every frame.
    pub fn pump(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            self.handle(ev);
        }
    }

    fn tick(&mut self) {
        self.now = time::now_secs();
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        if !self.toasts.is_empty() {
            self.ctx.request_repaint_after(Duration::from_millis(500));
        }
        if self.ctx.input(|i| i.focused) && matches!(self.current(), Screen::Home) {
            self.check_new_posts();
        }
        self.poll_unread();
        // Timers need a wake-up even when nothing else happens.
        self.ctx.request_repaint_after(Duration::from_secs(20));
        if self.heights.len() > 5000 {
            self.heights.clear();
        }
    }

    pub fn frame(&mut self, ui: &mut egui::Ui) {
        self.pump();
        self.tick();
        let dropped: Vec<PathBuf> = self.ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() && self.compose.is_some() {
            self.attach_paths(dropped);
        }
        crate::ui::root(self, ui);
        self.images.end_frame();
    }

    fn handle(&mut self, ev: Event) {
        match ev {
            Event::Feeds { req, result } => {
                if req != self.home.feeds_req {
                    return;
                }
                self.home.feeds_loading = false;
                match result {
                    Ok(feeds) => {
                        self.home.feeds = feeds;
                        if self.home.active >= self.home.feeds.len() {
                            self.home.active = 0;
                        }
                        let active = self.home.active;
                        self.select_feed(active);
                    }
                    Err(e) => {
                        self.home.feeds_error = Some(e.clone());
                        self.fail(e);
                    }
                }
            }
            Event::FeedItems {
                req,
                append,
                result,
            } => {
                let mut result = Some(result);
                let mut failed = None;
                let mut lists: Vec<&mut Listing<FeedItem>> = Vec::new();
                for c in self.home.columns.values_mut() {
                    lists.push(&mut c.list);
                }
                for s in &mut self.stack {
                    if let Screen::Profile(p) = s {
                        lists.extend(p.lists.iter_mut());
                    }
                }
                for l in lists {
                    if l.owns(req) {
                        if let Some(r) = result.take() {
                            if let Err(e) = &r {
                                failed = Some(e.clone());
                            }
                            l.finish(append, r);
                        }
                        break;
                    }
                }
                if let Some(e) = failed {
                    self.fail(e);
                }
            }
            Event::NewCheck { id, keys } => {
                if let Some(col) = self.home.columns.get_mut(&id)
                    && let Some(first) = col.list.items.first().map(FeedItem::key)
                {
                    match keys.iter().position(|k| *k == first) {
                        Some(0) => col.new_count = None,
                        Some(n) => {
                            col.new_count = Some(n);
                            col.new_more = false;
                        }
                        None => {
                            col.new_count = Some(keys.len());
                            col.new_more = true;
                        }
                    }
                }
            }
            Event::Thread { req, result } => {
                let mut failed = None;
                for s in &mut self.stack {
                    if let Screen::Thread(t) = s
                        && t.req == req
                    {
                        t.loading = false;
                        match result {
                            Ok(th) => t.thread = Some(th),
                            Err(e) => {
                                failed = Some(e.clone());
                                t.error = Some(e);
                            }
                        }
                        break;
                    }
                }
                if let Some(e) = failed {
                    self.fail(e);
                }
            }
            Event::Profile { req, result } => {
                let mut failed = None;
                for s in &mut self.stack {
                    if let Screen::Profile(p) = s
                        && p.req == req
                    {
                        p.loading = false;
                        match result {
                            Ok(pr) => p.profile = Some(pr),
                            Err(e) => {
                                failed = Some(e.clone());
                                p.error = Some(e);
                            }
                        }
                        break;
                    }
                }
                if let Some(e) = failed {
                    self.fail(e);
                }
            }
            Event::People {
                req,
                append,
                result,
            } => {
                if self.search.people.owns(req) {
                    if let Err(e) = &result {
                        let e = e.clone();
                        self.fail(e);
                    }
                    self.search.people.finish(append, result);
                }
            }
            Event::Posts {
                req,
                append,
                result,
            } => {
                if self.search.posts.owns(req) {
                    if let Err(e) = &result {
                        let e = e.clone();
                        self.fail(e);
                    }
                    self.search.posts.finish(append, result);
                }
            }
            Event::Notifs {
                req,
                append,
                result,
            } => {
                if self.notifs.list.owns(req) {
                    let ok = result.is_ok();
                    if let Err(e) = &result {
                        let e = e.clone();
                        self.fail(e);
                    }
                    self.notifs.list.finish(append, result);
                    if ok && !append {
                        self.notifs.unread = 0;
                        self.bg(|b, _| {
                            if let Err(e) = b.mark_notifications_seen() {
                                log::debug!("updateSeen: {e:#}");
                            }
                        });
                    }
                }
            }
            Event::Unread(r) => match r {
                Ok(n) => self.notifs.unread = n,
                Err(e) => {
                    log::debug!("unread count: {e}");
                    if self.backend.session_expired() {
                        self.expired = true;
                    }
                }
            },
            Event::Created { uri, rel, result } => match result {
                Ok(rec) => self.for_each_post_mut(&uri, &mut |p| match rel {
                    Rel::Like => p.finish_like(rec.clone()),
                    Rel::Repost => p.finish_repost(rec.clone()),
                }),
                Err(e) => {
                    self.for_each_post_mut(&uri, &mut |p| match rel {
                        Rel::Like => p.revert_like(),
                        Rel::Repost => p.revert_repost(),
                    });
                    self.fail(e);
                }
            },
            Event::Deleted {
                uri,
                rel,
                record,
                result,
            } => {
                if let Err(e) = result {
                    self.for_each_post_mut(&uri, &mut |p| match rel {
                        Rel::Like => p.revert_unlike(record.clone()),
                        Rel::Repost => p.revert_unrepost(record.clone()),
                    });
                    self.fail(e);
                }
            }
            Event::Followed { id, result } => match result {
                Ok(rec) => self.for_each_profile_mut(&id, &mut |p| {
                    if p.following.as_deref() == Some(PENDING) {
                        p.following = Some(rec.clone());
                    }
                }),
                Err(e) => {
                    self.for_each_profile_mut(&id, &mut |p| {
                        if p.following.as_deref() == Some(PENDING) {
                            p.following = None;
                            p.followers = p.followers.saturating_sub(1);
                        }
                    });
                    self.fail(e);
                }
            },
            Event::Unfollowed { id, record, result } => {
                if let Err(e) = result {
                    self.for_each_profile_mut(&id, &mut |p| {
                        if p.following.is_none() {
                            p.following = Some(record.clone());
                            p.followers = p.followers.saturating_add(1);
                        }
                    });
                    self.fail(e);
                }
            }
            Event::Posted {
                compose,
                reply_parent,
                result,
            } => {
                if self.compose.as_ref().is_none_or(|c| c.id != compose) {
                    return;
                }
                match result {
                    Ok(_) => {
                        self.compose = None;
                        self.toast("Posted.", false);
                        if let Some(parent) = reply_parent {
                            self.for_each_post_mut(&parent, &mut |p| {
                                p.reply_count = p.reply_count.saturating_add(1)
                            });
                        }
                        self.refresh();
                    }
                    Err(e) => {
                        if self.backend.session_expired() {
                            self.expired = true;
                        }
                        if let Some(c) = self.compose.as_mut() {
                            c.posting = false;
                            c.error = Some(e);
                        }
                    }
                }
            }
            Event::Attached { compose, result } => {
                let ctx = self.ctx.clone();
                let Some(c) = self.compose.as_mut().filter(|c| c.id == compose) else {
                    return;
                };
                c.preparing = c.preparing.saturating_sub(1);
                match result {
                    Ok((prepared, thumb)) => {
                        let tex = ctx.load_texture(
                            format!("compose-{}", c.images.len()),
                            thumb,
                            egui::TextureOptions::LINEAR,
                        );
                        c.images.push(ComposeImage {
                            prepared,
                            alt: String::new(),
                            thumb: Some(tex),
                        });
                    }
                    Err(e) => c.error = Some(e),
                }
            }
            Event::Picked(paths) => self.attach_paths(paths),
            Event::SignedIn(r) => match r {
                Ok(client) => {
                    let (Some(did), Some(handle)) = (client.did(), client.handle()) else {
                        return;
                    };
                    self.cfg.upsert_account(AccountEntry {
                        did,
                        handle,
                        pds: client.pds().unwrap_or_default(),
                    });
                    self.save_config();
                    self.login = None;
                    self.settings_open = false;
                    self.set_backend(Arc::new(AtprotoBackend::new(client)));
                    self.toast("Signed in.", false);
                }
                Err(e) => {
                    if let Some(l) = self.login.as_mut() {
                        l.busy = false;
                        l.password.clear();
                        l.need_code = l.need_code || e.need_code;
                        l.error = Some(e.message);
                    }
                }
            },
        }
    }
}

#[cfg(windows)]
fn pick_files_blocking() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp"])
        .pick_files()
        .unwrap_or_default()
}

/// Linux and other Unix: there is no portable native dialog without GTK, so ask the desktop's
/// own tool. Without one, drag and drop still works.
#[cfg(all(unix, not(target_os = "macos")))]
fn pick_files_blocking() -> Vec<PathBuf> {
    use std::process::Command;
    let zenity = Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title=Choose pictures",
            "--file-filter=Pictures | *.png *.jpg *.jpeg *.gif *.webp",
        ])
        .output();
    let out = match zenity {
        Ok(o) => o,
        Err(_) => match Command::new("kdialog")
            .args([
                "--getopenfilename",
                ".",
                "*.png *.jpg *.jpeg *.gif *.webp|Pictures",
                "--multiple",
                "--separate-output",
            ])
            .output()
        {
            Ok(o) => o,
            Err(_) => return Vec::new(),
        },
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

struct EframeApp(App);

impl eframe::App for EframeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.frame(ui);
    }
}

pub const APP_ID: &str = "aerie";

pub fn run() -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("aerie")
            .with_app_id(APP_ID)
            .with_icon(crate::ui::window_icon())
            .with_inner_size([1060.0, 820.0])
            .with_min_inner_size([520.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "aerie",
        options,
        Box::new(|cc| Ok(Box::new(EframeApp(App::new_real(cc.egui_ctx.clone()))))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
