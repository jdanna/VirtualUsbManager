//! Proxmox VE API client: API-token or ticket auth, 2FA, ticket renewal.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::{Method, Response};
use serde_json::Value;
use tokio::sync::RwLock;
use url::Url;

use crate::error::{Error, Result};
use crate::tls::{self, FailedCert};

/// Renew a ticket after this age. Proxmox tickets expire after two hours.
const TICKET_RENEW_AFTER: Duration = Duration::from_secs(90 * 60);

/// The calls that the inventory and the move logic need. Tests use a fake.
pub trait Api: Send + Sync {
    fn get(&self, path: &str, query: &[(&str, String)]) -> impl Future<Output = Result<Value>> + Send;
    fn put(&self, path: &str, form: &[(&str, String)]) -> impl Future<Output = Result<Value>> + Send;
}

#[derive(Clone, Debug)]
pub enum Credentials {
    /// `user` is `name@realm`. `token_id` is the token name, or the full
    /// `name@realm!token` id.
    Token { user: String, token_id: String, secret: String },
    Password { user: String, password: String },
}

#[derive(Clone)]
enum Auth {
    None,
    Token(String),
    Ticket { user: String, ticket: String, csrf: String, issued: Instant },
    Tfa { user: String, challenge: String },
}

pub struct PveClient {
    origin: Url,
    http: reqwest::Client,
    pinned: Option<String>,
    failed: FailedCert,
    auth: RwLock<Auth>,
}

/// Makes `https://host:8006/` from what the user typed. Adds `https://` and
/// port 8006 when they are missing, and drops any path (such as `/#v1:0:...`).
pub fn normalize_url(input: &str) -> Result<Url> {
    let s = input.trim();
    if s.is_empty() {
        return Err(Error::Invalid("Enter the server address.".into()));
    }
    let full = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
    let mut url = Url::parse(&full).map_err(|e| Error::Invalid(format!("The server address is not valid: {e}")))?;
    if url.scheme() != "https" {
        return Err(Error::Invalid("Use an https:// address. Proxmox serves its API over HTTPS only.".into()));
    }
    if url.host_str().is_none_or(|h| h.is_empty()) {
        return Err(Error::Invalid("The server address has no host name.".into()));
    }
    if url.port().is_none() && !has_explicit_port(&full) {
        let _ = url.set_port(Some(8006));
    }
    url.set_path("/");
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

/// True if the authority part of `url` names a port (`:443` included, which
/// `Url::port()` reports as `None`).
fn has_explicit_port(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    match host_port.rfind(']') {
        Some(i) => host_port[i..].contains(':'),
        None => host_port.contains(':'),
    }
}

/// Adds the method prefix that `/access/ticket` expects to a 2FA code.
fn tfa_password(code: &str) -> String {
    let code = code.trim();
    if ["totp:", "recovery:", "yubico:", "webauthn:"].iter().any(|p| code.starts_with(p)) {
        code.to_string()
    } else if code.chars().all(|c| c.is_ascii_digit()) {
        format!("totp:{code}")
    } else if code.len() == 44 && code.chars().all(|c| c.is_ascii_lowercase()) {
        format!("yubico:{code}")
    } else {
        format!("recovery:{code}")
    }
}

/// Reads the 2FA methods from a half-finished `PVE:!tfa!{...}` ticket.
fn tfa_methods(challenge: &str) -> Vec<String> {
    let parsed = challenge
        .find("!tfa!")
        .map(|i| &challenge[i + 5..])
        .map(percent_decode)
        .and_then(|rest| {
            let end = rest.rfind('}')?;
            serde_json::from_str::<Value>(&rest[..=end]).ok()
        });
    let mut methods: Vec<String> = match parsed {
        Some(Value::Object(map)) => map
            .into_iter()
            .filter(|(_, v)| match v {
                Value::Bool(b) => *b,
                Value::Null => false,
                Value::Array(a) => !a.is_empty(),
                _ => true,
            })
            .map(|(k, _)| k)
            .collect(),
        _ => vec![],
    };
    if methods.is_empty() {
        methods.push("totp".into());
    }
    methods
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        Value::String(s) => !s.is_empty() && s != "0",
        _ => false,
    }
}

impl PveClient {
    /// `pinned` is a trusted certificate fingerprint, or `None` to use CA roots.
    pub fn new(url: &str, pinned: Option<String>) -> Result<Self> {
        let origin = normalize_url(url)?;
        let failed: FailedCert = Arc::new(Mutex::new(None));
        let config = tls::client_config(pinned.clone(), failed.clone())?;
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(config)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("VirtualUsbManager/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| Error::Network(format!("HTTP setup failed: {e}")))?;
        Ok(Self { origin, http, pinned, failed, auth: RwLock::new(Auth::None) })
    }

    pub fn origin(&self) -> &Url {
        &self.origin
    }

    /// Logs in. For a password login that needs 2FA, returns
    /// `Error::TfaRequired`; then call `submit_tfa`. Returns the user id.
    pub async fn login(&self, creds: &Credentials) -> Result<String> {
        match creds {
            Credentials::Token { user, token_id, secret } => {
                let full_id = if token_id.contains('!') { token_id.trim().to_string() } else { format!("{}!{}", user.trim(), token_id.trim()) };
                *self.auth.write().await = Auth::Token(format!("PVEAPIToken={}={}", full_id, secret.trim()));
                // A token is not checked until it is used. This call checks it.
                if let Err(e) = self.request(Method::GET, "/version", &[], &[]).await {
                    *self.auth.write().await = Auth::None;
                    return Err(e);
                }
                Ok(full_id)
            }
            Credentials::Password { user, password } => {
                let form = [("username", user.trim().to_string()), ("password", password.clone()), ("new-format", "1".into())];
                let data = self.send(Method::POST, "/access/ticket", &[], &form, None).await?;
                self.accept_ticket(user.trim(), &data).await
            }
        }
    }

    pub async fn submit_tfa(&self, code: &str) -> Result<String> {
        let (user, challenge) = match &*self.auth.read().await {
            Auth::Tfa { user, challenge } => (user.clone(), challenge.clone()),
            _ => return Err(Error::Auth("No two-factor login is in progress. Connect again.".into())),
        };
        let form = [
            ("username", user.clone()),
            ("tfa-challenge", challenge),
            ("password", tfa_password(code)),
            ("new-format", "1".into()),
        ];
        let data = self.send(Method::POST, "/access/ticket", &[], &form, None).await?;
        self.accept_ticket(&user, &data).await
    }

    async fn accept_ticket(&self, user: &str, data: &Value) -> Result<String> {
        let ticket = data["ticket"].as_str().ok_or_else(|| Error::Auth("Proxmox sent no ticket.".into()))?.to_string();
        let user = data["username"].as_str().unwrap_or(user).to_string();
        if truthy(&data["NeedTFA"]) {
            let methods = tfa_methods(&ticket);
            *self.auth.write().await = Auth::Tfa { user, challenge: ticket };
            return Err(Error::TfaRequired { methods });
        }
        let csrf = data["CSRFPreventionToken"].as_str().unwrap_or_default().to_string();
        *self.auth.write().await = Auth::Ticket { user: user.clone(), ticket, csrf, issued: Instant::now() };
        Ok(user)
    }

    /// Renews the ticket before it expires. A valid ticket is its own password.
    async fn renew_if_old(&self) -> Result<()> {
        let (user, ticket) = match &*self.auth.read().await {
            Auth::Ticket { user, ticket, issued, .. } if issued.elapsed() > TICKET_RENEW_AFTER => (user.clone(), ticket.clone()),
            _ => return Ok(()),
        };
        let form = [("username", user.clone()), ("password", ticket)];
        let data = self.send(Method::POST, "/access/ticket", &[], &form, None).await?;
        self.accept_ticket(&user, &data).await.map(|_| ())
    }

    async fn request(&self, method: Method, path: &str, query: &[(&str, String)], form: &[(&str, String)]) -> Result<Value> {
        self.renew_if_old().await?;
        let auth = self.auth.read().await.clone();
        if matches!(auth, Auth::None | Auth::Tfa { .. }) {
            return Err(Error::Auth("Not logged in.".into()));
        }
        self.send(method, path, query, form, Some(&auth)).await
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        form: &[(&str, String)],
        auth: Option<&Auth>,
    ) -> Result<Value> {
        let url = format!("{}api2/json{}", self.origin, path);
        let mut req = self.http.request(method.clone(), url).query(query);
        match auth {
            Some(Auth::Token(header)) => req = req.header("Authorization", header),
            Some(Auth::Ticket { ticket, csrf, .. }) => {
                req = req.header("Cookie", format!("PVEAuthCookie={ticket}"));
                if method != Method::GET {
                    req = req.header("CSRFPreventionToken", csrf);
                }
            }
            _ => {}
        }
        if method != Method::GET {
            req = req.form(form);
        }
        if let Ok(mut slot) = self.failed.lock() {
            *slot = None;
        }
        match req.send().await {
            Ok(resp) => read_response(resp).await,
            Err(e) => Err(self.network_error(e)),
        }
    }

    fn network_error(&self, e: reqwest::Error) -> Error {
        let failed = self.failed.lock().ok().and_then(|mut s| s.take());
        if let Some(fingerprint) = failed {
            return match &self.pinned {
                Some(expected) => Error::CertChanged { fingerprint, expected: expected.clone() },
                None => Error::UntrustedCert { fingerprint },
            };
        }
        let mut msg = if e.is_timeout() {
            "The server did not answer in time.".to_string()
        } else if e.is_connect() {
            "Could not connect to the server.".to_string()
        } else {
            "The request failed.".to_string()
        };
        // The innermost cause usually names the real problem (DNS, refused, TLS).
        let mut source: Option<&dyn std::error::Error> = std::error::Error::source(&e);
        let mut last = None;
        while let Some(s) = source {
            last = Some(s.to_string());
            source = s.source();
        }
        if let Some(detail) = last {
            msg.push_str(&format!(" ({detail})"));
        }
        Error::Network(msg)
    }
}

async fn read_response(resp: Response) -> Result<Value> {
    let status = resp.status();
    // Proxmox puts the error text in the HTTP reason phrase.
    let reason = resp
        .extensions()
        .get::<hyper::ext::ReasonPhrase>()
        .map(|r| String::from_utf8_lossy(r.as_bytes()).trim().to_string());
    let body = resp.text().await.map_err(|e| Error::Network(format!("Could not read the response: {e}")))?;
    let json: Option<Value> = serde_json::from_str(&body).ok();
    if status.is_success() {
        return Ok(json.map(|mut v| v["data"].take()).unwrap_or(Value::Null));
    }
    let mut message = json
        .as_ref()
        .and_then(|v| v["message"].as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(reason)
        .unwrap_or_else(|| status.canonical_reason().unwrap_or("Request failed").to_string());
    if let Some(Value::Object(errors)) = json.as_ref().map(|v| &v["errors"]) {
        for (param, err) in errors {
            message.push_str(&format!("\n{param}: {}", err.as_str().unwrap_or_default().trim()));
        }
    }
    if status.as_u16() == 401 {
        return Err(Error::Auth(format!("Proxmox rejected the login: {message}")));
    }
    Err(Error::Api { status: status.as_u16(), message })
}

impl Api for PveClient {
    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.request(Method::GET, path, query, &[]).await
    }

    async fn put(&self, path: &str, form: &[(&str, String)]) -> Result<Value> {
        self.request(Method::PUT, path, &[], form).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(normalize_url("pve.lan").unwrap().as_str(), "https://pve.lan:8006/");
        assert_eq!(normalize_url("https://pve.lan:8006/#v1:0:18").unwrap().as_str(), "https://pve.lan:8006/");
        assert_eq!(normalize_url("https://pve.example.com:443").unwrap().as_str(), "https://pve.example.com/");
        assert_eq!(normalize_url("10.0.0.5:9000").unwrap().as_str(), "https://10.0.0.5:9000/");
        assert_eq!(normalize_url("[fd00::5]").unwrap().as_str(), "https://[fd00::5]:8006/");
        assert!(normalize_url("http://pve.lan").is_err());
        assert!(normalize_url("  ").is_err());
    }

    #[test]
    fn tfa_codes() {
        assert_eq!(tfa_password("123456"), "totp:123456");
        assert_eq!(tfa_password("a1b2-c3d4-e5f6-0011"), "recovery:a1b2-c3d4-e5f6-0011");
        assert_eq!(tfa_password("totp:654321"), "totp:654321");
        assert_eq!(tfa_password(&"c".repeat(44)), format!("yubico:{}", "c".repeat(44)));
    }

    #[test]
    fn tfa_method_list() {
        let t = r#"PVE:!tfa!{"totp":true,"recovery":["a"],"webauthn":null}:6560D4E5::sig"#;
        let mut m = tfa_methods(t);
        m.sort();
        assert_eq!(m, vec!["recovery", "totp"]);
        let enc = "PVE:!tfa!%7B%22yubico%22%3Atrue%7D:6560D4E5::sig";
        assert_eq!(tfa_methods(enc), vec!["yubico"]);
        assert_eq!(tfa_methods("garbage"), vec!["totp"]);
    }
}
