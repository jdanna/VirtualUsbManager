//! Runs `PveClient` against a local HTTPS server with a self-signed
//! certificate: certificate trust, token and ticket auth, 2FA, and errors.

use std::collections::HashMap;
use std::sync::Arc;

use pve_usb::error::Error;
use pve_usb::tls::fingerprint;
use pve_usb::{Api, Credentials, PveClient};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

type Handler = Arc<dyn Fn(&Request) -> (u16, &'static str, String) + Send + Sync>;

/// Starts the server. Returns its URL and its certificate fingerprint.
async fn serve(handler: Handler) -> (String, String) {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = CertificateDer::from(ck.cert.der().to_vec());
    let fp = fingerprint(cert.as_ref());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.key_pair.serialize_der()));
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else { return };
            let (acceptor, handler) = (acceptor.clone(), handler.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                let mut buf = vec![];
                let mut chunk = [0u8; 4096];
                let (head_end, req) = loop {
                    let n = tls.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..i]).to_string();
                        break (i + 4, head);
                    }
                };
                let mut lines = req.lines();
                let first: Vec<String> = lines.next().unwrap().split(' ').map(String::from).collect();
                let headers: HashMap<String, String> = lines
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                    .collect();
                let len: usize = headers.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
                while buf.len() < head_end + len {
                    let n = tls.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let body = String::from_utf8_lossy(&buf[head_end..]).to_string();
                let request = Request { method: first[0].clone(), path: first[1].clone(), headers, body };
                let (code, reason, body) = handler(&request);
                let resp = format!(
                    "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tls.write_all(resp.as_bytes()).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    (format!("https://localhost:{port}"), fp)
}

fn token_handler() -> Handler {
    Arc::new(|r: &Request| {
        let ok = r.headers.get("authorization").map(String::as_str) == Some("PVEAPIToken=root@pam!vum=s3cret");
        match (ok, r.path.as_str()) {
            (false, _) => (401, "invalid token value!", "{\"data\":null}".into()),
            (true, "/api2/json/version") => (200, "OK", r#"{"data":{"version":"8.4.1"}}"#.into()),
            (true, "/api2/json/nodes/pve1/qemu/100/config") => (
                400,
                "Parameter verification failed.",
                r#"{"data":null,"errors":{"usb5":"property is not defined in schema"}}"#.into(),
            ),
            _ => (404, "Not Found", "{\"data\":null}".into()),
        }
    })
}

fn token() -> Credentials {
    Credentials::Token { user: "root@pam".into(), token_id: "vum".into(), secret: "s3cret".into() }
}

#[tokio::test]
async fn untrusted_certificate_reports_fingerprint() {
    let (url, fp) = serve(token_handler()).await;
    let client = PveClient::new(&url, None).unwrap();
    match client.login(&token()).await {
        Err(Error::UntrustedCert { fingerprint }) => assert_eq!(fingerprint, fp),
        other => panic!("expected UntrustedCert, got {other:?}"),
    }
}

#[tokio::test]
async fn pinned_certificate_connects() {
    let (url, fp) = serve(token_handler()).await;
    let client = PveClient::new(&url, Some(fp.to_lowercase())).unwrap();
    assert_eq!(client.login(&token()).await.unwrap(), "root@pam!vum");
    let v = client.get("/version", &[]).await.unwrap();
    assert_eq!(v["version"], "8.4.1");
}

#[tokio::test]
async fn changed_certificate_is_refused() {
    let (url, fp) = serve(token_handler()).await;
    let wrong = "AA:".repeat(31) + "AA";
    let client = PveClient::new(&url, Some(wrong.clone())).unwrap();
    match client.login(&token()).await {
        Err(Error::CertChanged { fingerprint, expected }) => {
            assert_eq!(fingerprint, fp);
            assert_eq!(expected, wrong);
        }
        other => panic!("expected CertChanged, got {other:?}"),
    }
}

#[tokio::test]
async fn errors_carry_proxmox_messages() {
    let (url, fp) = serve(token_handler()).await;
    let client = PveClient::new(&url, Some(fp.clone())).unwrap();
    let bad = Credentials::Token { user: "root@pam".into(), token_id: "vum".into(), secret: "wrong".into() };
    match client.login(&bad).await {
        Err(Error::Auth(m)) => assert!(m.contains("invalid token value"), "{m}"),
        other => panic!("expected Auth, got {other:?}"),
    }
    let client = PveClient::new(&url, Some(fp)).unwrap();
    client.login(&token()).await.unwrap();
    match client.put("/nodes/pve1/qemu/100/config", &[("usb5", "host=1-2".into())]).await {
        Err(Error::Api { status: 400, message }) => {
            assert!(message.starts_with("Parameter verification failed."), "{message}");
            assert!(message.contains("usb5: property is not defined in schema"), "{message}");
        }
        other => panic!("expected Api error, got {other:?}"),
    }
}

#[tokio::test]
async fn password_login_with_totp() {
    let handler: Handler = Arc::new(|r: &Request| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/api2/json/access/ticket") if r.body.contains("tfa-challenge=") => {
            if r.body.contains("password=totp%3A123456") {
                (200, "OK", r#"{"data":{"username":"jo@pve","ticket":"PVE:jo@pve:FULL::sig","CSRFPreventionToken":"csrf1"}}"#.into())
            } else {
                (401, "authentication failure", "{\"data\":null}".into())
            }
        }
        ("POST", "/api2/json/access/ticket") if r.body.contains("password=pw") => (
            200,
            "OK",
            r#"{"data":{"username":"jo@pve","ticket":"PVE:!tfa!{\"totp\":true}:HALF::sig","NeedTFA":1}}"#.into(),
        ),
        ("PUT", "/api2/json/nodes/pve1/qemu/100/config") => {
            let cookie = r.headers.get("cookie").cloned().unwrap_or_default();
            let csrf = r.headers.get("csrfpreventiontoken").cloned().unwrap_or_default();
            if cookie == "PVEAuthCookie=PVE:jo@pve:FULL::sig" && csrf == "csrf1" && r.body == "delete=usb0" {
                (200, "OK", "{\"data\":null}".into())
            } else {
                (401, "permission denied - invalid csrf token", "{\"data\":null}".into())
            }
        }
        _ => (404, "Not Found", "{\"data\":null}".into()),
    });
    let (url, fp) = serve(handler).await;
    let client = PveClient::new(&url, Some(fp)).unwrap();
    let creds = Credentials::Password { user: "jo@pve".into(), password: "pw".into() };
    match client.login(&creds).await {
        Err(Error::TfaRequired { methods }) => assert_eq!(methods, vec!["totp"]),
        other => panic!("expected TfaRequired, got {other:?}"),
    }
    assert!(client.put("/nodes/pve1/qemu/100/config", &[]).await.is_err(), "no requests before 2FA");
    assert_eq!(client.submit_tfa("123456").await.unwrap(), "jo@pve");
    client.put("/nodes/pve1/qemu/100/config", &[("delete", "usb0".into())]).await.unwrap();
}

/// Tauri commands must return `Send` futures. A higher-ranked lifetime error
/// in a stream chain only shows up in a context like this one.
#[allow(dead_code)]
fn futures_are_send(client: &'static PveClient, inv: &'static pve_usb::Inventory) {
    fn is_send<T: Send>(_: T) {}
    let spawn_like = |f: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>| drop(f);
    spawn_like(Box::pin(async move {
        let _ = pve_usb::inventory::fetch(client).await;
    }));
    let dev = pve_usb::ops::DeviceRef { spec: String::new(), node: None, source: None };
    spawn_like(Box::pin(async move {
        let _ = pve_usb::ops::move_device(client, inv, &dev, None, true).await;
        let _ = pve_usb::ops::apply_group(client, inv, &[], None, true).await;
    }));
    is_send(client.login(&token()));
}
