//! A tiny HTTP abstraction so the whole protocol layer (sign-in, token refresh, posting, ...)
//! can be tested against scripted responses without a network.
//!
//! The real implementation is blocking `ureq`. Unlike [`crate::net`], it does not turn 4xx/5xx
//! into errors: XRPC answers failures with meaningful JSON bodies (`ExpiredToken`,
//! `AuthenticationRequired`, ...) that the caller needs to read.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context as _, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Body {
    Empty,
    /// `application/json`.
    Json(String),
    /// Raw bytes with an explicit content type (blob upload).
    Bytes {
        data: Vec<u8>,
        content_type: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Empty,
        }
    }

    pub fn post_json(url: impl Into<String>, body: &serde_json::Value) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Json(body.to_string()),
        }
    }

    pub fn post_bytes(url: impl Into<String>, data: Vec<u8>, content_type: &str) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Bytes {
                data,
                content_type: content_type.to_string(),
            },
        }
    }

    pub fn post_empty(url: impl Into<String>) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Empty,
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    pub fn header_value(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The JSON body, when there is one (tests).
    pub fn json_body(&self) -> Option<serde_json::Value> {
        match &self.body {
            Body::Json(s) => serde_json::from_str(s).ok(),
            _ => None,
        }
    }

    /// Request path without the query string.
    pub fn path(&self) -> &str {
        self.url.split('?').next().unwrap_or("")
    }
}

/// Requests carry tokens and passwords (headers, body): never print them.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?} {} (headers and body redacted)",
            self.method,
            self.path()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    pub status: u16,
    /// Header names are lower-case.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.body).context("parse JSON response")
    }
}

/// Anything that can perform a [`Request`]. Network failures are `Err`; any HTTP status is `Ok`.
pub trait Http: Send + Sync {
    fn send(&self, req: &Request) -> Result<Response>;
}

/// Percent-encoding for a query-string value.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `?k=v&k=v` (empty when there are no parameters).
pub fn query_string(params: &[(&str, &str)]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let joined = params
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("?{joined}")
}

/// The real thing: blocking `ureq`, rustls, 25 s timeout, statuses are not errors.
pub struct UreqHttp;

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(crate::net::USER_AGENT)
            .timeout_global(Some(Duration::from_secs(25)))
            .http_status_as_error(false)
            .build()
            .into()
    })
}

impl Http for UreqHttp {
    fn send(&self, req: &Request) -> Result<Response> {
        let path = req.path().to_string();
        let mut resp = match req.method {
            Method::Get => {
                let mut b = agent().get(&req.url);
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                b.call()
            }
            Method::Post => {
                let mut b = agent().post(&req.url);
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                match &req.body {
                    Body::Empty => b.send_empty(),
                    Body::Json(s) => b.header("Content-Type", "application/json").send(s),
                    Body::Bytes { data, content_type } => b
                        .header("Content-Type", content_type.as_str())
                        .send(&data[..]),
                }
            }
        }
        .with_context(|| format!("request to {path}"))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| {
                Some((
                    k.as_str().to_ascii_lowercase(),
                    v.to_str().ok()?.to_string(),
                ))
            })
            .collect();
        let body = resp
            .body_mut()
            .with_config()
            .limit(crate::net::MAX_BODY)
            .read_to_string()
            .with_context(|| format!("read body of {path}"))?;
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

#[cfg(test)]
pub mod mock {
    //! Scripted responses for tests: each call pops the next one, every request is recorded.

    use std::collections::VecDeque;
    use std::sync::Mutex;

    use anyhow::{Result, anyhow};

    use super::{Http, Request, Response};

    #[derive(Default)]
    pub struct MockHttp {
        replies: Mutex<VecDeque<Result<Response, String>>>,
        pub requests: Mutex<Vec<Request>>,
    }

    impl MockHttp {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn reply(&self, status: u16, body: &str) -> &Self {
            self.replies.lock().unwrap().push_back(Ok(Response {
                status,
                headers: Vec::new(),
                body: body.to_string(),
            }));
            self
        }

        pub fn network_error(&self) -> &Self {
            self.replies
                .lock()
                .unwrap()
                .push_back(Err("connection refused".into()));
            self
        }

        pub fn requests(&self) -> Vec<Request> {
            self.requests.lock().unwrap().clone()
        }

        pub fn remaining(&self) -> usize {
            self.replies.lock().unwrap().len()
        }
    }

    impl Http for MockHttp {
        fn send(&self, req: &Request) -> Result<Response> {
            self.requests.lock().unwrap().push(req.clone());
            match self.replies.lock().unwrap().pop_front() {
                Some(Ok(r)) => Ok(r),
                Some(Err(e)) => Err(anyhow!(e)),
                None => Err(anyhow!("mock: unexpected request {req:?}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_encoding() {
        assert_eq!(query_string(&[]), "");
        assert_eq!(
            query_string(&[("q", "rust lang&more"), ("limit", "30")]),
            "?q=rust%20lang%26more&limit=30"
        );
        assert_eq!(encode("a-b_c.d~"), "a-b_c.d~");
        assert_eq!(encode("\u{fc}"), "%C3%BC");
    }

    #[test]
    fn debug_never_shows_secrets() {
        let r = Request::post_json(
            "https://bsky.social/xrpc/com.atproto.server.createSession?x=secret",
            &serde_json::json!({"password": "secret"}),
        )
        .header("Authorization", "Bearer secret");
        let s = format!("{r:?}");
        assert!(!s.contains("secret"), "{s}");
    }
}
