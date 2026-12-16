//! Tauri commands. All Proxmox traffic goes through Rust, so the webview never
//! sees a ticket or a token secret, and there are no CORS or certificate
//! problems in the browser.

use std::sync::Arc;

use pve_usb::ops::{self, DeviceRef, Report, SlotRef, VmRef};
use pve_usb::store::{AuthKind, Config, Group, Profile, Settings, Store};
use pve_usb::{client, inventory, secrets, Credentials, Error, Inventory, PveClient};
use serde::Serialize;
use tauri::{Manager, State};
use tokio::sync::Mutex;

type CmdResult<T> = Result<T, Error>;

struct Session {
    profile_id: String,
    /// The user Proxmox reports, such as `root@pam` or `root@pam!token`.
    user: String,
    client: Arc<PveClient>,
}

/// A password login that waits for its 2FA code.
struct TfaLogin {
    profile_id: String,
    client: Arc<PveClient>,
    /// The secret the user typed, saved to the keychain after the login works.
    typed_secret: Option<String>,
}

struct AppState {
    store: Store,
    config: Mutex<Config>,
    session: Mutex<Option<Session>>,
    tfa: Mutex<Option<TfaLogin>>,
    /// One change to the cluster at a time.
    ops: Mutex<()>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionInfo {
    profile_id: String,
    user: String,
    server: String,
}

impl AppState {
    async fn profile(&self, id: &str) -> CmdResult<Profile> {
        self.config
            .lock()
            .await
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| Error::Invalid("This server is no longer saved.".into()))
    }

    async fn client(&self) -> CmdResult<(String, Arc<PveClient>)> {
        match &*self.session.lock().await {
            Some(s) => Ok((s.profile_id.clone(), s.client.clone())),
            None => Err(Error::Auth("Not connected.".into())),
        }
    }

    /// True for a root@pam password session. An API token of root is
    /// `root@pam!name`, which Proxmox does not treat as root.
    async fn is_root(&self) -> bool {
        self.session.lock().await.as_ref().is_some_and(|s| s.user == "root@pam")
    }

    async fn update<F: FnOnce(&mut Config) -> CmdResult<()>>(&self, f: F) -> CmdResult<Config> {
        let mut cfg = self.config.lock().await;
        let mut next = cfg.clone();
        f(&mut next)?;
        self.store.save(&next)?;
        *cfg = next;
        Ok(cfg.clone())
    }

    async fn finish_login(&self, profile_id: String, client: Arc<PveClient>, user: String, typed_secret: Option<String>) -> CmdResult<SessionInfo> {
        let profile = self.profile(&profile_id).await?;
        if profile.remember {
            if let Some(s) = typed_secret {
                // The login works without the keychain, so a keychain error is not fatal.
                if let Err(e) = secrets::set(&profile.id, &s) {
                    eprintln!("{e}");
                }
            }
        }
        let id = profile_id.clone();
        let _ = self
            .update(|c| {
                c.settings.last_profile = Some(id);
                Ok(())
            })
            .await;
        let server = client.origin().to_string();
        *self.session.lock().await = Some(Session { profile_id: profile_id.clone(), user: user.clone(), client });
        Ok(SessionInfo { profile_id, user, server })
    }
}

#[tauri::command]
async fn load_config(state: State<'_, AppState>) -> CmdResult<Config> {
    Ok(state.config.lock().await.clone())
}

#[tauri::command]
async fn save_profile(state: State<'_, AppState>, profile: Profile, secret: Option<String>) -> CmdResult<Config> {
    client::normalize_url(&profile.url)?;
    if profile.name.trim().is_empty() {
        return Err(Error::Invalid("Enter a name for this server.".into()));
    }
    if !profile.user.contains('@') {
        return Err(Error::Invalid("Enter the user as name@realm, for example root@pam.".into()));
    }
    if profile.auth == AuthKind::Token && profile.token_id.as_deref().is_none_or(|t| t.trim().is_empty()) {
        return Err(Error::Invalid("Enter the API token ID.".into()));
    }
    let mut profile = profile;
    let cfg = state
        .update(|c| {
            match c.profiles.iter_mut().find(|p| p.id == profile.id) {
                Some(old) => {
                    // A trusted certificate belongs to one address only.
                    profile.fingerprint = if old.url.trim() == profile.url.trim() { old.fingerprint.clone() } else { None };
                    *old = profile.clone();
                }
                None => {
                    profile.fingerprint = None;
                    c.profiles.push(profile.clone());
                }
            }
            Ok(())
        })
        .await?;
    if !profile.remember {
        secrets::delete(&profile.id);
    } else if let Some(s) = secret.filter(|s| !s.is_empty()) {
        secrets::set(&profile.id, &s)?;
    }
    Ok(cfg)
}

#[tauri::command]
async fn delete_profile(state: State<'_, AppState>, id: String) -> CmdResult<Config> {
    secrets::delete(&id);
    state
        .update(|c| {
            c.profiles.retain(|p| p.id != id);
            c.groups.retain(|g| g.profile_id != id);
            if c.settings.last_profile.as_deref() == Some(id.as_str()) {
                c.settings.last_profile = None;
            }
            Ok(())
        })
        .await
}

#[tauri::command]
fn has_secret(id: String) -> bool {
    secrets::get(&id).is_some()
}

#[tauri::command]
async fn connect(state: State<'_, AppState>, profile_id: String, secret: Option<String>) -> CmdResult<SessionInfo> {
    let profile = state.profile(&profile_id).await?;
    let typed_secret = secret.filter(|s| !s.is_empty());
    let stored = if profile.remember { secrets::get(&profile.id) } else { None };
    let what = match profile.auth {
        AuthKind::Token => "Enter the API token secret.",
        AuthKind::Password => "Enter the password.",
    };
    let secret = typed_secret.clone().or(stored).ok_or_else(|| Error::SecretRequired(what.into()))?;
    let client = Arc::new(PveClient::new(&profile.url, profile.fingerprint.clone())?);
    let creds = match profile.auth {
        AuthKind::Token => Credentials::Token { user: profile.user.clone(), token_id: profile.token_id.clone().unwrap_or_default(), secret },
        AuthKind::Password => Credentials::Password { user: profile.user.clone(), password: secret },
    };
    *state.session.lock().await = None;
    *state.tfa.lock().await = None;
    match client.login(&creds).await {
        Ok(user) => state.finish_login(profile_id, client, user, typed_secret).await,
        Err(Error::TfaRequired { methods }) => {
            *state.tfa.lock().await = Some(TfaLogin { profile_id, client, typed_secret });
            Err(Error::TfaRequired { methods })
        }
        Err(e) => Err(e),
    }
}

#[tauri::command]
async fn submit_tfa(state: State<'_, AppState>, code: String) -> CmdResult<SessionInfo> {
    let (profile_id, client, typed) = match &*state.tfa.lock().await {
        Some(t) => (t.profile_id.clone(), t.client.clone(), t.typed_secret.clone()),
        None => return Err(Error::Auth("No two-factor login is in progress. Connect again.".into())),
    };
    let user = client.submit_tfa(&code).await?;
    *state.tfa.lock().await = None;
    state.finish_login(profile_id, client, user, typed).await
}

#[tauri::command]
async fn trust_certificate(state: State<'_, AppState>, profile_id: String, fingerprint: String) -> CmdResult<Config> {
    if !pve_usb::tls::same_fingerprint(&fingerprint, &fingerprint) {
        return Err(Error::Invalid("That is not a SHA-256 fingerprint.".into()));
    }
    state
        .update(|c| match c.profiles.iter_mut().find(|p| p.id == profile_id) {
            Some(p) => {
                p.fingerprint = Some(fingerprint.to_uppercase());
                Ok(())
            }
            None => Err(Error::Invalid("This server is no longer saved.".into())),
        })
        .await
}

#[tauri::command]
async fn disconnect(state: State<'_, AppState>) -> CmdResult<()> {
    *state.session.lock().await = None;
    *state.tfa.lock().await = None;
    Ok(())
}

#[tauri::command]
async fn get_inventory(state: State<'_, AppState>) -> CmdResult<Inventory> {
    let (_, client) = state.client().await?;
    inventory::fetch(&*client).await
}

#[tauri::command]
async fn move_device(state: State<'_, AppState>, device: DeviceRef, target: Option<VmRef>) -> CmdResult<Report> {
    let (_, client) = state.client().await?;
    let _guard = state.ops.lock().await;
    let inv = inventory::fetch(&*client).await?;
    Ok(ops::move_device(&*client, &inv, &device, target.as_ref(), state.is_root().await).await)
}

#[tauri::command]
async fn detach(state: State<'_, AppState>, slot: SlotRef) -> CmdResult<Report> {
    let (_, client) = state.client().await?;
    let _guard = state.ops.lock().await;
    let inv = inventory::fetch(&*client).await?;
    Ok(ops::detach(&*client, &inv, &slot, state.is_root().await).await)
}

#[tauri::command]
async fn apply_group(state: State<'_, AppState>, group_id: String, target: Option<VmRef>) -> CmdResult<Report> {
    let (_, client) = state.client().await?;
    let group = state
        .config
        .lock()
        .await
        .groups
        .iter()
        .find(|g| g.id == group_id)
        .cloned()
        .ok_or_else(|| Error::Invalid("This group is no longer saved.".into()))?;
    let devices: Vec<DeviceRef> = group.items.iter().map(|i| DeviceRef { spec: i.spec.clone(), node: i.node.clone(), source: None }).collect();
    let _guard = state.ops.lock().await;
    let inv = inventory::fetch(&*client).await?;
    Ok(ops::apply_group(&*client, &inv, &devices, target.as_ref(), state.is_root().await).await)
}

#[tauri::command]
async fn save_group(state: State<'_, AppState>, group: Group) -> CmdResult<Config> {
    if group.name.trim().is_empty() {
        return Err(Error::Invalid("Enter a name for the group.".into()));
    }
    state
        .update(|c| {
            match c.groups.iter_mut().find(|g| g.id == group.id) {
                Some(g) => *g = group,
                None => c.groups.push(group),
            }
            Ok(())
        })
        .await
}

#[tauri::command]
async fn delete_group(state: State<'_, AppState>, id: String) -> CmdResult<Config> {
    state
        .update(|c| {
            c.groups.retain(|g| g.id != id);
            Ok(())
        })
        .await
}

#[tauri::command]
async fn save_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<Config> {
    state
        .update(|c| {
            c.settings.refresh_secs = settings.refresh_secs.min(3600);
            Ok(())
        })
        .await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let store = Store::new(app.path().app_config_dir()?.join("config.json"));
            let config = store.load();
            app.manage(AppState {
                store,
                config: Mutex::new(config),
                session: Mutex::new(None),
                tfa: Mutex::new(None),
                ops: Mutex::new(()),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_profile,
            delete_profile,
            has_secret,
            connect,
            submit_tfa,
            trust_certificate,
            disconnect,
            get_inventory,
            move_device,
            detach,
            apply_group,
            save_group,
            delete_group,
            save_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Virtual USB Manager");
}
