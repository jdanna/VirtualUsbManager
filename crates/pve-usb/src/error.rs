use serde::ser::{Serialize, SerializeStruct, Serializer};

/// Every failure the app shows to the user. The UI reads `kind` to pick a
/// dialog (trust a certificate, enter a 2FA code) and shows `message` otherwise.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The server's certificate is not trusted. Compare its fingerprint with the one in Proxmox (Node > System > Certificates) before you trust it.")]
    UntrustedCert { fingerprint: String },

    #[error("The server's certificate changed since you trusted it. Do not continue unless you replaced the certificate yourself.")]
    CertChanged { fingerprint: String, expected: String },

    #[error("Enter the code from your two-factor authenticator.")]
    TfaRequired { methods: Vec<String> },

    #[error("{0}")]
    SecretRequired(String),

    #[error("{0}")]
    Auth(String),

    #[error("{message}")]
    Api { status: u16, message: String },

    #[error("{0}")]
    Network(String),

    #[error("{0}")]
    Invalid(String),

    #[error("{0}")]
    Storage(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    fn kind(&self) -> &'static str {
        match self {
            Error::UntrustedCert { .. } => "untrustedCert",
            Error::CertChanged { .. } => "certChanged",
            Error::TfaRequired { .. } => "tfaRequired",
            Error::SecretRequired(_) => "secretRequired",
            Error::Auth(_) => "auth",
            Error::Api { .. } => "api",
            Error::Network(_) => "network",
            Error::Invalid(_) => "invalid",
            Error::Storage(_) => "storage",
        }
    }
}

/// Serialized as `{ kind, message, fingerprint?, expected?, methods?, status? }`
/// so the frontend gets one flat shape for every error.
impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Error", 6)?;
        st.serialize_field("kind", self.kind())?;
        st.serialize_field("message", &self.to_string())?;
        match self {
            Error::UntrustedCert { fingerprint } => st.serialize_field("fingerprint", fingerprint)?,
            Error::CertChanged { fingerprint, expected } => {
                st.serialize_field("fingerprint", fingerprint)?;
                st.serialize_field("expected", expected)?;
            }
            Error::TfaRequired { methods } => st.serialize_field("methods", methods)?,
            Error::Api { status, .. } => st.serialize_field("status", status)?,
            _ => {}
        }
        st.end()
    }
}
