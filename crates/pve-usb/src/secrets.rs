//! Passwords and API token secrets in the system keychain: macOS Keychain,
//! Windows Credential Manager, or the Secret Service on Linux (GNOME Keyring,
//! KWallet).

use crate::error::{Error, Result};

const SERVICE: &str = "tools.retrograde.virtualusbmanager";

fn entry(profile_id: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, profile_id).map_err(|e| Error::Storage(format!("The system keychain is not available: {e}")))
}

/// The stored secret, or None if there is none or the keychain is not available.
pub fn get(profile_id: &str) -> Option<String> {
    entry(profile_id).ok()?.get_password().ok()
}

pub fn set(profile_id: &str, secret: &str) -> Result<()> {
    entry(profile_id)?
        .set_password(secret)
        .map_err(|e| Error::Storage(format!("Could not save the secret in the system keychain: {e}")))
}

pub fn delete(profile_id: &str) {
    if let Ok(e) = entry(profile_id) {
        let _ = e.delete_credential();
    }
}
