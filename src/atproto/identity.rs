//! Finding an account's DID and personal data server (PDS) from a handle or DID.
//!
//! handle -> DID: the AppView's `resolveHandle` (it covers both the DNS TXT and the
//! `/.well-known/atproto-did` methods), with a direct well-known fetch as a fallback.
//! DID -> PDS: the DID document (`did:plc` from plc.directory, `did:web` from the host).

use anyhow::{Context as _, Result, anyhow, bail};

use super::lexicon::{DidDocument, DidResponse};
use crate::http::{Http, Request, encode};
use crate::richtext::is_valid_handle;

pub const PUBLIC_APPVIEW: &str = "https://public.api.bsky.app";
pub const PLC_DIRECTORY: &str = "https://plc.directory";
/// Where e-mail sign-in goes, and the default server in the sign-in form.
pub const DEFAULT_PDS: &str = "https://bsky.social";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub did: String,
    pub pds: String,
}

pub fn is_did(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("did:") else {
        return false;
    };
    let Some((method, id)) = rest.split_once(':') else {
        return false;
    };
    !id.is_empty()
        && matches!(method, "plc" | "web")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:%-".contains(&b))
}

/// Normalizes what a user types in the handle box: trims, drops a leading `@`, lower-cases.
pub fn clean_identifier(input: &str) -> String {
    input
        .trim()
        .trim_start_matches('@')
        .trim_start_matches("at://")
        .trim()
        .to_ascii_lowercase()
}

pub fn resolve_handle(http: &dyn Http, handle: &str) -> Result<String> {
    if !is_valid_handle(handle) {
        bail!("\"{handle}\" is not a valid handle (expected something like name.bsky.social)");
    }
    let url = format!(
        "{PUBLIC_APPVIEW}/xrpc/com.atproto.identity.resolveHandle?handle={}",
        encode(handle)
    );
    let first = http.send(&Request::get(url));
    if let Ok(r) = &first
        && r.is_success()
        && let Ok(d) = r.json::<DidResponse>()
        && is_did(&d.did)
    {
        return Ok(d.did);
    }
    // Fallback: the handle's own web server.
    let well_known = format!("https://{handle}/.well-known/atproto-did");
    match http.send(&Request::get(well_known)) {
        Ok(r) if r.is_success() => {
            let did = r.body.trim().to_string();
            if is_did(&did) {
                return Ok(did);
            }
            bail!("the handle's server did not return a DID");
        }
        _ => {}
    }
    match first {
        Ok(r) if r.status == 400 => bail!("handle \"{handle}\" was not found"),
        Ok(r) => bail!("could not resolve \"{handle}\" (HTTP {})", r.status),
        Err(e) => Err(e).context("could not reach the handle resolver"),
    }
}

pub fn resolve_did_doc(http: &dyn Http, did: &str) -> Result<DidDocument> {
    if !is_did(did) {
        bail!("\"{did}\" is not a valid DID");
    }
    let url = if let Some(host) = did.strip_prefix("did:web:") {
        // Ports are encoded as %3A in did:web.
        let host = host.replace("%3A", ":").replace("%3a", ":");
        // Only a bare host (and port) is supported, not did:web paths.
        if host.contains('/')
            || host.contains(':') && host.matches(':').count() > 1
            || host.is_empty()
        {
            bail!("unsupported did:web identifier");
        }
        format!("https://{host}/.well-known/did.json")
    } else {
        format!("{PLC_DIRECTORY}/{did}")
    };
    let r = http
        .send(&Request::get(url))
        .context("could not fetch the DID document")?;
    if !r.is_success() {
        bail!(
            "the DID document for {did} was not found (HTTP {})",
            r.status
        );
    }
    r.json::<DidDocument>()
}

/// The `#atproto_pds` service endpoint of a DID document. Only `https` is accepted, plus plain
/// `http` for localhost development servers.
pub fn pds_endpoint(doc: &DidDocument) -> Option<String> {
    let svc = doc.service.iter().find(|s| {
        (s.id == "#atproto_pds" || s.id.ends_with("#atproto_pds"))
            && s.kind == "AtprotoPersonalDataServer"
    })?;
    let url = svc.endpoint.as_str()?.trim_end_matches('/').to_string();
    let ok = url.starts_with("https://")
        || url.starts_with("http://localhost")
        || url.starts_with("http://127.0.0.1");
    ok.then_some(url)
}

/// Handle or DID -> DID plus PDS.
pub fn resolve(http: &dyn Http, identifier: &str) -> Result<Resolved> {
    let id = clean_identifier(identifier);
    let did = if is_did(&id) {
        id
    } else {
        resolve_handle(http, &id)?
    };
    let doc = resolve_did_doc(http, &did)?;
    let pds = pds_endpoint(&doc).ok_or_else(|| anyhow!("{did} does not declare a data server"))?;
    Ok(Resolved { did, pds })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::mock::MockHttp;

    const DOC: &str = r##"{"id":"did:plc:abcdefghijklmnopqrstuvwx","service":[
        {"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://morel.us-east.host.bsky.network"}]}"##;

    #[test]
    fn did_syntax() {
        assert!(is_did("did:plc:z72i7hdynmk6r22z27h6tvur"));
        assert!(is_did("did:web:example.com"));
        assert!(!is_did("did:key:abc"));
        assert!(!is_did("did:plc:"));
        assert!(!is_did("alice.bsky.social"));
        assert!(!is_did("did:plc:a/b"));
    }

    #[test]
    fn identifiers_are_cleaned() {
        assert_eq!(
            clean_identifier("  @Alice.Bsky.Social "),
            "alice.bsky.social"
        );
        assert_eq!(clean_identifier("at://bob.test"), "bob.test");
    }

    #[test]
    fn handle_to_did_to_pds() {
        let http = MockHttp::new();
        http.reply(200, r#"{"did":"did:plc:abcdefghijklmnopqrstuvwx"}"#)
            .reply(200, DOC);
        let r = resolve(&http, "@Alice.Test").unwrap();
        assert_eq!(r.did, "did:plc:abcdefghijklmnopqrstuvwx");
        assert_eq!(r.pds, "https://morel.us-east.host.bsky.network");
        let reqs = http.requests();
        assert!(reqs[0].url.contains("resolveHandle?handle=alice.test"));
        assert_eq!(
            reqs[1].url,
            "https://plc.directory/did:plc:abcdefghijklmnopqrstuvwx"
        );
    }

    #[test]
    fn did_input_skips_handle_resolution() {
        let http = MockHttp::new();
        http.reply(200, DOC);
        let r = resolve(&http, "did:plc:abcdefghijklmnopqrstuvwx").unwrap();
        assert_eq!(r.pds, "https://morel.us-east.host.bsky.network");
        assert_eq!(http.requests().len(), 1);
    }

    #[test]
    fn did_web_uses_well_known() {
        let http = MockHttp::new();
        http.reply(
            200,
            r##"{"id":"did:web:example.com","service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.example.com/"}]}"##,
        );
        let r = resolve(&http, "did:web:example.com").unwrap();
        assert_eq!(r.pds, "https://pds.example.com");
        assert_eq!(
            http.requests()[0].url,
            "https://example.com/.well-known/did.json"
        );
    }

    #[test]
    fn falls_back_to_well_known_handle_file() {
        let http = MockHttp::new();
        http.reply(400, r#"{"error":"InvalidRequest"}"#)
            .reply(200, "did:plc:abcdefghijklmnopqrstuvwx\n");
        let did = resolve_handle(&http, "custom.example.com").unwrap();
        assert_eq!(did, "did:plc:abcdefghijklmnopqrstuvwx");
        assert_eq!(
            http.requests()[1].url,
            "https://custom.example.com/.well-known/atproto-did"
        );
    }

    #[test]
    fn unknown_handle_has_a_clear_error() {
        let http = MockHttp::new();
        http.reply(
            400,
            r#"{"error":"InvalidRequest","message":"Unable to resolve handle"}"#,
        )
        .reply(404, "");
        let e = resolve_handle(&http, "nobody.example.com").unwrap_err();
        assert!(e.to_string().contains("was not found"), "{e}");
    }

    #[test]
    fn invalid_handle_never_hits_the_network() {
        let http = MockHttp::new();
        assert!(resolve_handle(&http, "not a handle").is_err());
        assert!(resolve_handle(&http, "../../etc").is_err());
        assert!(http.requests().is_empty());
    }

    #[test]
    fn insecure_or_missing_pds_is_rejected() {
        let doc: DidDocument = serde_json::from_str(
            r##"{"service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"http://evil.example"}]}"##,
        )
        .unwrap();
        assert_eq!(pds_endpoint(&doc), None);
        assert_eq!(pds_endpoint(&DidDocument::default()), None);
        let local: DidDocument = serde_json::from_str(
            r##"{"service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"http://localhost:2583"}]}"##,
        )
        .unwrap();
        assert_eq!(
            pds_endpoint(&local).as_deref(),
            Some("http://localhost:2583")
        );
    }
}
