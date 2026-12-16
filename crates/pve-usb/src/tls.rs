//! TLS for Proxmox servers.
//!
//! Most Proxmox hosts use the self-signed certificate made at install time.
//! The app does not turn verification off for them. With no pinned
//! fingerprint, the server must present a chain that the built-in CA roots
//! trust. With a pinned fingerprint, the server must present exactly that
//! certificate (the hostname and the chain are then not checked).
//!
//! When verification fails, the verifier stores the SHA-256 fingerprint of the
//! presented certificate, so the UI can show it and ask the user to trust it.

use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// Holds the fingerprint of the last certificate that failed verification.
pub type FailedCert = Arc<Mutex<Option<String>>>;

/// SHA-256 of a DER certificate, as colon-separated upper-case hex. This is
/// the format that the Proxmox web UI shows.
pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// Compares two fingerprints. Ignores case, colons and spaces.
pub fn same_fingerprint(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_ascii_lowercase();
    let (a, b) = (norm(a), norm(b));
    a.len() == 64 && a == b
}

#[derive(Debug)]
struct Verifier {
    pinned: Option<String>,
    webpki: Arc<WebPkiServerVerifier>,
    provider: Arc<CryptoProvider>,
    failed: FailedCert,
}

impl Verifier {
    fn record(&self, fp: String) {
        if let Ok(mut slot) = self.failed.lock() {
            *slot = Some(fp);
        }
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let fp = fingerprint(end_entity.as_ref());
        if let Some(pin) = &self.pinned {
            if same_fingerprint(pin, &fp) {
                return Ok(ServerCertVerified::assertion());
            }
            self.record(fp);
            return Err(rustls::Error::General("certificate does not match the pinned fingerprint".into()));
        }
        self.webpki
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            .inspect_err(|_| self.record(fp))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Builds the rustls config for one server. `failed` receives the fingerprint
/// of a certificate that fails verification.
pub fn client_config(pinned: Option<String>, failed: FailedCert) -> Result<ClientConfig> {
    // ring has no post-quantum key exchange, so rustls marks it deprecated.
    // aws-lc-rs has it, but needs a C toolchain with CMake on every CI runner.
    // ring is sufficient for an admin API on a LAN.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots: RootCertStore = webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect();
    let webpki = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|e| Error::Network(format!("TLS setup failed: {e}")))?;
    let verifier = Verifier { pinned, webpki, provider: provider.clone(), failed };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Network(format!("TLS setup failed: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_format() {
        let fp = fingerprint(b"abc");
        assert_eq!(fp.len(), 32 * 3 - 1);
        assert!(fp.starts_with("BA:78:16:BF"));
    }

    #[test]
    fn fingerprint_compare() {
        let fp = fingerprint(b"abc");
        assert!(same_fingerprint(&fp, &fp.to_lowercase().replace(':', "")));
        assert!(!same_fingerprint(&fp, &fingerprint(b"abd")));
        assert!(!same_fingerprint("", ""));
    }
}
