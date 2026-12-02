//! XRPC client: signed-in or public requests, token refresh, and error mapping.
//!
//! One [`AtpClient`] per account. Requests go to the account's PDS; `app.bsky.*` calls carry the
//! `atproto-proxy` header so any PDS forwards them to the Bluesky AppView. Without a session the
//! client talks to the public AppView read-only.
//!
//! Token life cycle: the access token expires after a short time. A request answered with
//! `ExpiredToken` triggers one refresh (serialized by a lock, because a refresh token is
//! single-use and two threads must not spend it twice) and one retry. When the refresh token is
//! refused the session is dropped from the credential store and [`is_session_expired`] reports it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, anyhow};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::identity::{self, DEFAULT_PDS, PUBLIC_APPVIEW};
use super::lexicon::SessionResponse;
use super::session::{Session, TokenStore};
use crate::http::{Http, Request, Response, query_string};

/// Sent with `app.bsky.*` requests so the PDS proxies them to the Bluesky AppView.
const APPVIEW_PROXY: &str = "did:web:api.bsky.app#bsky_appview";

/// An error answer from the server (`{"error": "...", "message": "..."}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub error: String,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            write!(f, "{} (HTTP {})", self.error, self.status)
        } else {
            write!(f, "{}: {} (HTTP {})", self.error, self.message, self.status)
        }
    }
}

impl std::error::Error for ApiError {}

impl ApiError {
    fn from_response(r: &Response) -> Self {
        let v: Value = serde_json::from_str(&r.body).unwrap_or_default();
        let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let mut error = field("error");
        if error.is_empty() {
            error = format!("HTTP{}", r.status);
        }
        Self {
            status: r.status,
            error,
            message: field("message"),
        }
    }
}

const SESSION_EXPIRED: &str = "SessionExpired";

fn api_error(e: &anyhow::Error) -> Option<&ApiError> {
    e.chain().find_map(|c| c.downcast_ref::<ApiError>())
}

/// True when the stored session can no longer be used and the user must sign in again.
pub fn is_session_expired(e: &anyhow::Error) -> bool {
    api_error(e).is_some_and(|a| a.error == SESSION_EXPIRED)
}

/// Sign-in answered "an e-mail code is needed" (2FA).
pub fn needs_auth_factor(e: &anyhow::Error) -> bool {
    api_error(e).is_some_and(|a| a.error == "AuthFactorTokenRequired")
}

/// A short sentence for the UI. Server texts are shown when they are useful; transport
/// problems and well-known error names get a plain-English explanation.
pub fn describe(e: &anyhow::Error) -> String {
    if let Some(a) = api_error(e) {
        return match (a.error.as_str(), a.status) {
            (SESSION_EXPIRED, _) | ("ExpiredToken" | "InvalidToken", _) => {
                "Your session has expired. Sign in again.".into()
            }
            ("AuthFactorTokenRequired", _) => {
                "This account needs the code Bluesky just e-mailed you.".into()
            }
            ("AuthenticationRequired", 401) if a.message.to_lowercase().contains("password") => {
                "Wrong handle or password. Use an app password (Settings > App Passwords on bsky.app).".into()
            }
            ("AuthenticationRequired", _) => "You need to sign in to do that.".into(),
            ("RateLimitExceeded", _) | (_, 429) => {
                "Bluesky is rate limiting requests. Wait a moment and try again.".into()
            }
            ("AccountTakedown", _) => "This account has been taken down.".into(),
            ("AccountDeactivated", _) => "This account is deactivated.".into(),
            ("BlobTooLarge", _) => "That image is too large for Bluesky.".into(),
            (_, s) if s >= 500 => format!("Bluesky had a server problem (HTTP {s}). Try again soon."),
            _ if !a.message.is_empty() => a.message.clone(),
            _ => a.to_string(),
        };
    }
    // Transport errors carry no ApiError: show the root cause without the request chain noise.
    let root = e.root_cause().to_string();
    let lower = root.to_lowercase();
    if lower.contains("dns")
        || lower.contains("connect")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("refused")
    {
        return "Can't reach Bluesky. Check your internet connection.".into();
    }
    format!("{e:#}")
}

enum Kind<'a> {
    Query(&'a [(&'a str, &'a str)]),
    Json(&'a Value),
    Blob(&'a [u8], &'a str),
}

pub struct AtpClient {
    http: Arc<dyn Http>,
    store: Option<Arc<dyn TokenStore>>,
    session: Mutex<Option<Session>>,
    refresh_lock: Mutex<()>,
    expired: AtomicBool,
}

impl AtpClient {
    /// Read-only client for the public AppView, no account.
    pub fn public(http: Arc<dyn Http>) -> Self {
        Self {
            http,
            store: None,
            session: Mutex::new(None),
            refresh_lock: Mutex::new(()),
            expired: AtomicBool::new(false),
        }
    }

    /// Client for a stored session.
    pub fn with_session(http: Arc<dyn Http>, store: Arc<dyn TokenStore>, session: Session) -> Self {
        Self {
            http,
            store: Some(store),
            session: Mutex::new(Some(session)),
            refresh_lock: Mutex::new(()),
            expired: AtomicBool::new(false),
        }
    }

    /// Signs in with a handle, DID or e-mail plus an app password. The session is saved to
    /// `store` before this returns.
    pub fn sign_in(
        http: Arc<dyn Http>,
        store: Arc<dyn TokenStore>,
        identifier: &str,
        password: &str,
        auth_factor: Option<&str>,
        server: Option<&str>,
    ) -> Result<Self> {
        let ident = identity::clean_identifier(identifier);
        if ident.is_empty() || password.is_empty() {
            return Err(anyhow!(
                "Enter your handle (or e-mail) and an app password."
            ));
        }
        let server = server
            .map(|s| s.trim().trim_end_matches('/'))
            .filter(|s| !s.is_empty());
        let (login_id, pds) = if ident.contains('@') {
            // E-mail address: there is no DID to resolve, the server finds the account.
            (ident.clone(), server.unwrap_or(DEFAULT_PDS).to_string())
        } else {
            let r = identity::resolve(http.as_ref(), &ident)?;
            (ident.clone(), server.map(str::to_string).unwrap_or(r.pds))
        };
        if !pds.starts_with("https://") && !pds.starts_with("http://localhost") {
            return Err(anyhow!("The server address must start with https://"));
        }
        let mut body = json!({"identifier": login_id, "password": password});
        if let Some(code) = auth_factor.map(str::trim).filter(|c| !c.is_empty()) {
            body["authFactorToken"] = json!(code);
        }
        let req = Request::post_json(
            format!("{pds}/xrpc/com.atproto.server.createSession"),
            &body,
        );
        let resp = http
            .send(&req)
            .context("could not reach the server to sign in")?;
        if !resp.is_success() {
            return Err(ApiError::from_response(&resp).into());
        }
        let s: SessionResponse = resp.json()?;
        if s.did.is_empty() || s.access_jwt.is_empty() || s.refresh_jwt.is_empty() {
            return Err(anyhow!("The server answered with an incomplete session."));
        }
        let pds = s
            .did_doc
            .as_ref()
            .and_then(identity::pds_endpoint)
            .unwrap_or(pds);
        let session = Session {
            did: s.did,
            handle: s.handle,
            access_jwt: s.access_jwt,
            refresh_jwt: s.refresh_jwt,
            pds,
        };
        store
            .save(&session)
            .context("sign-in worked but the session could not be saved to the OS keychain")?;
        Ok(Self::with_session(http, store, session))
    }

    pub fn is_signed_in(&self) -> bool {
        self.session.lock().map(|s| s.is_some()).unwrap_or(false)
    }

    pub fn is_expired(&self) -> bool {
        self.expired.load(Ordering::Relaxed)
    }

    pub fn did(&self) -> Option<String> {
        self.session.lock().ok()?.as_ref().map(|s| s.did.clone())
    }

    pub fn handle(&self) -> Option<String> {
        self.session.lock().ok()?.as_ref().map(|s| s.handle.clone())
    }

    /// The account's PDS address (for the saved account list).
    pub fn pds(&self) -> Option<String> {
        self.snapshot().map(|s| s.pds)
    }

    fn snapshot(&self) -> Option<Session> {
        self.session.lock().ok()?.clone()
    }

    fn build(&self, nsid: &str, kind: &Kind<'_>, session: Option<&Session>) -> Request {
        let host = session.map(|s| s.pds.as_str()).unwrap_or(PUBLIC_APPVIEW);
        let url = format!("{host}/xrpc/{nsid}");
        let mut req = match kind {
            Kind::Query(params) => Request::get(format!("{url}{}", query_string(params))),
            Kind::Json(body) => Request::post_json(url, body),
            Kind::Blob(data, mime) => Request::post_bytes(url, data.to_vec(), mime),
        };
        if let Some(s) = session {
            req = req.header("Authorization", format!("Bearer {}", s.access_jwt));
            if nsid.starts_with("app.bsky.") {
                req = req.header("atproto-proxy", APPVIEW_PROXY);
            }
        }
        req
    }

    fn execute(&self, nsid: &str, kind: &Kind<'_>) -> Result<Response> {
        let mut snap = self.snapshot();
        if snap.is_some() && self.is_expired() {
            return Err(ApiError {
                status: 401,
                error: SESSION_EXPIRED.into(),
                message: String::new(),
            }
            .into());
        }
        // A session restored from the keychain may have no access token yet.
        if let Some(s) = &snap
            && s.access_jwt.is_empty()
        {
            self.refresh("")?;
            snap = self.snapshot();
        }
        let resp = self
            .http
            .send(&self.build(nsid, kind, snap.as_ref()))
            .with_context(|| format!("request {nsid} failed"))?;
        if let Some(s) = &snap
            && !resp.is_success()
            && matches!(resp.status, 400 | 401)
            && ApiError::from_response(&resp).error == "ExpiredToken"
        {
            self.refresh(&s.access_jwt)?;
            let snap = self.snapshot();
            let resp = self
                .http
                .send(&self.build(nsid, kind, snap.as_ref()))
                .with_context(|| format!("request {nsid} failed"))?;
            return check(resp);
        }
        check(resp)
    }

    /// Spends the refresh token. `stale` is the access token the caller found expired: when it
    /// no longer matches, another thread already refreshed and there is nothing to do.
    fn refresh(&self, stale: &str) -> Result<()> {
        let _guard = self
            .refresh_lock
            .lock()
            .map_err(|_| anyhow!("refresh lock poisoned"))?;
        let Some(cur) = self.snapshot() else {
            return Err(anyhow!("not signed in"));
        };
        if cur.access_jwt != stale {
            return Ok(());
        }
        let req = Request::post_empty(format!(
            "{}/xrpc/com.atproto.server.refreshSession",
            cur.pds
        ))
        .header("Authorization", format!("Bearer {}", cur.refresh_jwt));
        let resp = self
            .http
            .send(&req)
            .context("could not refresh the session")?;
        if !resp.is_success() {
            let err = ApiError::from_response(&resp);
            if matches!(resp.status, 400 | 401) {
                // The refresh token itself was refused: the session is over.
                log::info!(
                    "refresh token rejected ({}); signing out locally",
                    err.error
                );
                self.expired.store(true, Ordering::Relaxed);
                if let Some(store) = &self.store {
                    store.clear(&cur.did).ok();
                }
                return Err(ApiError {
                    status: resp.status,
                    error: SESSION_EXPIRED.into(),
                    message: err.message,
                }
                .into());
            }
            // Server trouble: keep the session, the user can try again.
            return Err(err.into());
        }
        let r: SessionResponse = resp.json()?;
        if r.access_jwt.is_empty() || r.refresh_jwt.is_empty() {
            return Err(anyhow!("The server answered with an incomplete session."));
        }
        let new = Session {
            did: cur.did.clone(),
            handle: if r.handle.is_empty() {
                cur.handle
            } else {
                r.handle
            },
            access_jwt: r.access_jwt,
            refresh_jwt: r.refresh_jwt,
            pds: r
                .did_doc
                .as_ref()
                .and_then(identity::pds_endpoint)
                .unwrap_or(cur.pds),
        };
        if let Some(store) = &self.store
            && let Err(e) = store.save(&new)
        {
            log::warn!("could not save the refreshed session: {e:#}");
        }
        if let Ok(mut s) = self.session.lock() {
            *s = Some(new);
        }
        Ok(())
    }

    /// GET `/xrpc/<nsid>?params`.
    pub fn query<T: DeserializeOwned>(&self, nsid: &str, params: &[(&str, &str)]) -> Result<T> {
        let resp = self.execute(nsid, &Kind::Query(params))?;
        resp.json()
            .with_context(|| format!("unexpected answer from {nsid}"))
    }

    /// POST `/xrpc/<nsid>` with a JSON body and a JSON answer.
    pub fn procedure<T: DeserializeOwned>(&self, nsid: &str, body: &Value) -> Result<T> {
        let resp = self.execute(nsid, &Kind::Json(body))?;
        resp.json()
            .with_context(|| format!("unexpected answer from {nsid}"))
    }

    /// POST with a JSON body where the answer does not matter.
    pub fn procedure_unit(&self, nsid: &str, body: &Value) -> Result<()> {
        self.execute(nsid, &Kind::Json(body)).map(|_| ())
    }

    /// `com.atproto.repo.uploadBlob`: returns the blob reference to embed in a record.
    pub fn upload_blob(&self, data: &[u8], mime: &str) -> Result<Value> {
        let resp = self.execute("com.atproto.repo.uploadBlob", &Kind::Blob(data, mime))?;
        let r: super::lexicon::UploadBlobResponse =
            resp.json().context("unexpected upload answer")?;
        Ok(r.blob)
    }

    /// Ends the session on the server (best effort) and forgets it locally.
    pub fn sign_out(&self) {
        let Some(s) = self.snapshot() else { return };
        let req = Request::post_empty(format!("{}/xrpc/com.atproto.server.deleteSession", s.pds))
            .header("Authorization", format!("Bearer {}", s.refresh_jwt));
        if let Err(e) = self.http.send(&req) {
            log::info!("deleteSession failed (ignored): {e:#}");
        }
        if let Some(store) = &self.store {
            store.clear(&s.did).ok();
        }
    }
}

fn check(resp: Response) -> Result<Response> {
    if resp.is_success() {
        Ok(resp)
    } else {
        Err(ApiError::from_response(&resp).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atproto::session::MemoryStore;
    use crate::http::mock::MockHttp;

    const DOC: &str = r##"{"id":"did:plc:abcdefghijklmnopqrstuvwx","service":[
        {"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.example.com"}]}"##;
    const SESSION: &str = r#"{"accessJwt":"acc1","refreshJwt":"ref1","handle":"alice.test","did":"did:plc:abcdefghijklmnopqrstuvwx"}"#;

    fn session() -> Session {
        Session {
            did: "did:plc:abcdefghijklmnopqrstuvwx".into(),
            handle: "alice.test".into(),
            access_jwt: "acc0".into(),
            refresh_jwt: "ref0".into(),
            pds: "https://pds.example.com".into(),
        }
    }

    fn client(http: &Arc<MockHttp>, store: &Arc<MemoryStore>) -> AtpClient {
        store.save(&session()).unwrap();
        AtpClient::with_session(http.clone(), store.clone(), session())
    }

    #[test]
    fn sign_in_resolves_the_pds_and_stores_the_session() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, r#"{"did":"did:plc:abcdefghijklmnopqrstuvwx"}"#)
            .reply(200, DOC)
            .reply(200, SESSION);
        let store = Arc::new(MemoryStore::default());
        let c = AtpClient::sign_in(
            http.clone(),
            store.clone(),
            "@Alice.test",
            "app-pass-word-1234",
            None,
            None,
        )
        .unwrap();
        assert_eq!(c.did().as_deref(), Some("did:plc:abcdefghijklmnopqrstuvwx"));
        let reqs = http.requests();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[2].path(),
            "https://pds.example.com/xrpc/com.atproto.server.createSession"
        );
        let body = reqs[2].json_body().unwrap();
        assert_eq!(body["identifier"], "alice.test");
        assert_eq!(body["password"], "app-pass-word-1234");
        assert!(body.get("authFactorToken").is_none());
        let saved = store.get("did:plc:abcdefghijklmnopqrstuvwx").unwrap();
        assert_eq!(saved.access_jwt, "acc1");
        assert_eq!(saved.refresh_jwt, "ref1");
        assert_eq!(saved.pds, "https://pds.example.com");
    }

    #[test]
    fn email_sign_in_uses_the_default_server_without_resolution() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, SESSION);
        let store = Arc::new(MemoryStore::default());
        AtpClient::sign_in(
            http.clone(),
            store,
            "me@example.com",
            "pw",
            Some(" 123456 "),
            None,
        )
        .unwrap();
        let reqs = http.requests();
        assert_eq!(reqs.len(), 1);
        assert!(
            reqs[0]
                .url
                .starts_with("https://bsky.social/xrpc/com.atproto.server.createSession")
        );
        let body = reqs[0].json_body().unwrap();
        assert_eq!(body["identifier"], "me@example.com");
        assert_eq!(body["authFactorToken"], "123456");
    }

    #[test]
    fn wrong_password_and_two_factor_are_distinguishable() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, r#"{"did":"did:plc:abcdefghijklmnopqrstuvwx"}"#)
            .reply(200, DOC)
            .reply(
                401,
                r#"{"error":"AuthenticationRequired","message":"Invalid identifier or password"}"#,
            );
        let store = Arc::new(MemoryStore::default());
        let e = AtpClient::sign_in(http.clone(), store.clone(), "alice.test", "bad", None, None)
            .err()
            .unwrap();
        assert!(
            describe(&e).starts_with("Wrong handle or password"),
            "{}",
            describe(&e)
        );
        assert!(store.is_empty());

        let http = Arc::new(MockHttp::new());
        http.reply(401, r#"{"error":"AuthFactorTokenRequired","message":"A sign in code has been sent to your email address"}"#);
        let e = AtpClient::sign_in(http, store, "me@example.com", "pw", None, None)
            .err()
            .unwrap();
        assert!(needs_auth_factor(&e));
    }

    #[test]
    fn sign_in_rejects_empty_input_and_insecure_servers() {
        let http = Arc::new(MockHttp::new());
        let store = Arc::new(MemoryStore::default());
        assert!(AtpClient::sign_in(http.clone(), store.clone(), "", "pw", None, None).is_err());
        assert!(
            AtpClient::sign_in(http.clone(), store.clone(), "a@b.com", "", None, None).is_err()
        );
        let e = AtpClient::sign_in(
            http.clone(),
            store,
            "a@b.com",
            "pw",
            None,
            Some("http://evil.example"),
        )
        .err()
        .unwrap();
        assert!(e.to_string().contains("https://"));
        assert!(http.requests().is_empty());
    }

    #[test]
    fn queries_carry_the_token_and_the_appview_proxy_header() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, r#"{"count": 3}"#)
            .reply(200, r#"{"did":"x"}"#);
        let store = Arc::new(MemoryStore::default());
        let c = client(&http, &store);
        let n: super::super::lexicon::UnreadCount = c
            .query("app.bsky.notification.getUnreadCount", &[])
            .unwrap();
        assert_eq!(n.count, 3);
        let _: super::super::lexicon::DidResponse = c
            .query(
                "com.atproto.identity.resolveHandle",
                &[("handle", "a.test")],
            )
            .unwrap();
        let reqs = http.requests();
        assert_eq!(reqs[0].header_value("authorization"), Some("Bearer acc0"));
        assert_eq!(reqs[0].header_value("atproto-proxy"), Some(APPVIEW_PROXY));
        assert!(
            reqs[0]
                .url
                .starts_with("https://pds.example.com/xrpc/app.bsky.notification.getUnreadCount")
        );
        // com.atproto calls are answered by the PDS itself.
        assert_eq!(reqs[1].header_value("atproto-proxy"), None);
    }

    #[test]
    fn public_client_has_no_auth_and_uses_the_public_appview() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, r#"{"feed":[]}"#);
        let c = AtpClient::public(http.clone());
        let _: super::super::lexicon::FeedPage = c
            .query("app.bsky.feed.getAuthorFeed", &[("actor", "bsky.app")])
            .unwrap();
        let r = &http.requests()[0];
        assert!(r.url.starts_with(
            "https://public.api.bsky.app/xrpc/app.bsky.feed.getAuthorFeed?actor=bsky.app"
        ));
        assert_eq!(r.header_value("authorization"), None);
        assert!(!c.is_signed_in());
    }

    #[test]
    fn expired_access_token_is_refreshed_once_and_the_request_retried() {
        let http = Arc::new(MockHttp::new());
        http.reply(400, r#"{"error":"ExpiredToken","message":"Token has expired"}"#)
            .reply(
                200,
                r#"{"accessJwt":"acc2","refreshJwt":"ref2","handle":"alice.test","did":"did:plc:abcdefghijklmnopqrstuvwx"}"#,
            )
            .reply(200, r#"{"count": 7}"#);
        let store = Arc::new(MemoryStore::default());
        let c = client(&http, &store);
        let n: super::super::lexicon::UnreadCount = c
            .query("app.bsky.notification.getUnreadCount", &[])
            .unwrap();
        assert_eq!(n.count, 7);
        let reqs = http.requests();
        assert_eq!(reqs.len(), 3);
        assert!(reqs[1].url.ends_with("com.atproto.server.refreshSession"));
        // The refresh call authenticates with the refresh token, the retry with the new access token.
        assert_eq!(reqs[1].header_value("authorization"), Some("Bearer ref0"));
        assert_eq!(reqs[2].header_value("authorization"), Some("Bearer acc2"));
        let saved = store.get("did:plc:abcdefghijklmnopqrstuvwx").unwrap();
        assert_eq!(
            (saved.access_jwt.as_str(), saved.refresh_jwt.as_str()),
            ("acc2", "ref2")
        );
    }

    #[test]
    fn a_stale_refresh_request_does_nothing() {
        let http = Arc::new(MockHttp::new());
        let store = Arc::new(MemoryStore::default());
        let c = client(&http, &store);
        // Another thread already replaced "old": no network call, no second use of the refresh token.
        c.refresh("old").unwrap();
        assert!(http.requests().is_empty());
    }

    #[test]
    fn rejected_refresh_token_ends_the_session_and_clears_the_keychain() {
        let http = Arc::new(MockHttp::new());
        http.reply(400, r#"{"error":"ExpiredToken"}"#).reply(
            400,
            r#"{"error":"ExpiredToken","message":"Token has been revoked"}"#,
        );
        let store = Arc::new(MemoryStore::default());
        let c = client(&http, &store);
        let e = c
            .query::<Value>("app.bsky.notification.getUnreadCount", &[])
            .unwrap_err();
        assert!(is_session_expired(&e), "{e:#}");
        assert!(c.is_expired());
        assert!(store.is_empty(), "keychain entry must be removed");
        assert_eq!(describe(&e), "Your session has expired. Sign in again.");
        // Later calls fail fast without touching the network.
        let before = http.requests().len();
        assert!(is_session_expired(
            &c.query::<Value>("x.y.z", &[]).unwrap_err()
        ));
        assert_eq!(http.requests().len(), before);
    }

    #[test]
    fn network_failure_during_refresh_keeps_the_session() {
        let http = Arc::new(MockHttp::new());
        http.reply(400, r#"{"error":"ExpiredToken"}"#)
            .network_error();
        let store = Arc::new(MemoryStore::default());
        let c = client(&http, &store);
        let e = c
            .query::<Value>("app.bsky.feed.getTimeline", &[])
            .unwrap_err();
        assert!(!is_session_expired(&e));
        assert!(!c.is_expired());
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn restored_session_without_access_token_refreshes_first() {
        let http = Arc::new(MockHttp::new());
        http.reply(
            200,
            r#"{"accessJwt":"fresh","refreshJwt":"ref9","handle":"alice.test","did":"did:plc:abcdefghijklmnopqrstuvwx"}"#,
        )
        .reply(200, r#"{"count": 1}"#);
        let store = Arc::new(MemoryStore::default());
        let mut s = session();
        s.access_jwt.clear();
        let c = AtpClient::with_session(http.clone(), store, s);
        let _: Value = c
            .query("app.bsky.notification.getUnreadCount", &[])
            .unwrap();
        let reqs = http.requests();
        assert!(reqs[0].url.ends_with("refreshSession"));
        assert_eq!(reqs[1].header_value("authorization"), Some("Bearer fresh"));
    }

    #[test]
    fn error_descriptions_are_readable() {
        let rate: anyhow::Error = ApiError {
            status: 429,
            error: "RateLimitExceeded".into(),
            message: String::new(),
        }
        .into();
        assert!(describe(&rate).contains("rate limiting"));
        let server: anyhow::Error = ApiError {
            status: 502,
            error: "UpstreamFailure".into(),
            message: String::new(),
        }
        .into();
        assert!(describe(&server).contains("502"));
        let other: anyhow::Error = ApiError {
            status: 400,
            error: "InvalidRequest".into(),
            message: "Record not found".into(),
        }
        .into();
        assert_eq!(describe(&other), "Record not found");
        let net = anyhow!("Connection refused (os error 111)").context("request x failed");
        assert!(describe(&net).starts_with("Can't reach Bluesky"));
    }

    #[test]
    fn sign_out_calls_delete_session_and_clears_the_store() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, "{}");
        let store = Arc::new(MemoryStore::default());
        let c = client(&http, &store);
        c.sign_out();
        assert!(
            http.requests()[0]
                .url
                .ends_with("com.atproto.server.deleteSession")
        );
        assert_eq!(
            http.requests()[0].header_value("authorization"),
            Some("Bearer ref0")
        );
        assert!(store.is_empty());
    }

    #[test]
    fn blob_upload_sends_raw_bytes_and_returns_the_reference() {
        let http = Arc::new(MockHttp::new());
        http.reply(
            200,
            r#"{"blob":{"$type":"blob","ref":{"$link":"bafk"},"mimeType":"image/jpeg","size":3}}"#,
        );
        let store = Arc::new(MemoryStore::default());
        let c = client(&http, &store);
        let blob = c.upload_blob(&[1, 2, 3], "image/jpeg").unwrap();
        assert_eq!(blob["ref"]["$link"], "bafk");
        match &http.requests()[0].body {
            crate::http::Body::Bytes { data, content_type } => {
                assert_eq!(data, &[1, 2, 3]);
                assert_eq!(content_type, "image/jpeg");
            }
            other => panic!(
                "unexpected body {}",
                matches!(other, crate::http::Body::Empty)
            ),
        }
    }
}
