//! Who may use the app: signed in, and on Hatchling Lifetime.
//!
//! Signing in happens in the browser. The app listens on a port of this computer only, opens
//! get-hatchling.com/desktop/connect with that port, a state value and a PKCE challenge, and
//! gets a one-time code back on that port after the user clicks Allow. It trades the code for
//! a session (a short access token and a refresh token that changes at every use).
//!
//! What the account may do comes from `GET /api/desktop/me`. The answer carries an
//! entitlement the server signed (Ed25519). This file checks that signature with the public
//! key below, and that the entitlement is for this session and for the question just asked
//! (a nonce). So a plan cannot be made up by editing a file, by playing back an old answer or
//! one given to somebody else, or by answering in the server's place.
//!
//! The session and the last entitlement live in Credential Manager on Windows and in a file
//! only the user can read on macOS (see FileVault), not in config.json and not in the web view.
//!
//! The plan is asked again at every start and every few hours. Without a connection the last
//! entitlement counts until the server's date on it runs out (7 days after it was signed).
//! The clock cannot be turned back to stretch that: the latest time ever seen is kept too.
//!
//! All of this is decided here, not in a page. While the gate is closed the mascot's window
//! stays hidden, every command but the few of this file is refused (see `allows`), and the
//! shortcut, Send to and the local hook do nothing.

use crate::{PET, SETTINGS, pet};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

const SITE: &str = "https://get-hatchling.com";
/// The public half of the key the site signs entitlements with (`GET /api/desktop/key`, and
/// `node scripts/desktop-signing-key.mjs --check` in the site's repository). 32 bytes, base64url.
const PUBLIC_KEY: &str = "_B2vmupEp9uPgDQ3lXC9eueNFWkXDtpl_a588vhYQbc";
/// What is signed is this, then the entitlement's base64url text.
const DOMAIN: &str = "hatchling-desktop-entitlement-v1.";
const KEYCHAIN_SERVICE: &str = "com.get-hatchling.desktop";
/// Development builds keep their own session, so trying one never signs the installed app out.
const KEYCHAIN_ACCOUNT: &str = if cfg!(debug_assertions) { "session-dev" } else { "session" };
pub const GATE: &str = "gate";

/// Ask the plan again this often while the app runs.
const RECHECK: Duration = Duration::from_secs(4 * 60 * 60);
/// After a check that could not reach the site, try again this soon.
const RETRY: Duration = Duration::from_secs(10 * 60);
/// While the sign-in window shows (not on Lifetime yet, or no answer): look this often, so
/// the app opens by itself soon after Lifetime is bought.
const RETRY_AT_GATE: Duration = Duration::from_secs(60);
/// The browser has this long to come back with a code.
/// How long the app waits for the browser. Signing in by email link can take a while.
const SIGN_IN_WAIT: Duration = Duration::from_secs(15 * 60);
/// "Checking your licence" stays up at least this long after a sign-in, so it can be read.
const CHECK_SHOWN: Duration = Duration::from_millis(1100);

// ---------- Small helpers ----------

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 3);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..=chunk.len() {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        acc = acc << 6 | B64.iter().position(|b| *b == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Only letters, digits, `-` and `_`, as every code, state and token here is.
fn is_token_text(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 32 random bytes as 43 characters.
fn random_text() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "This computer could not make a random number.".to_string())?;
    Ok(b64url(&bytes))
}

/// The PKCE challenge for a verifier (S256).
pub fn challenge_of(verifier: &str) -> String {
    b64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref())
}

fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The name of this computer, for the list of signed-in devices on the dashboard.
fn device_name() -> String {
    let name = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default();
    let name: String = name.chars().filter(|c| c.is_alphanumeric() || " -_.".contains(*c)).take(32).collect();
    let name = name.trim();
    let kind = if cfg!(windows) { "Windows PC" } else if cfg!(target_os = "macos") { "Mac" } else { "Computer" };
    if name.is_empty() { kind.to_string() } else { name.to_string() }
}

// ---------- The signed entitlement ----------

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entitlement {
    pub v: u32,
    /// The account.
    pub sub: String,
    /// The session it was signed for.
    pub sid: String,
    pub plan: String,
    pub lifetime: bool,
    /// The account may hide the "Made with Hatchling" tag.
    pub brand: bool,
    pub name: String,
    /// When the server signed it, and until when it counts (seconds since 1970).
    pub iat: u64,
    pub exp: u64,
    /// The random value the app sent with the question.
    pub nonce: String,
}

/// Read an entitlement, if the server's key signed it. `key` is the 32 byte public key.
pub fn read_entitlement(token: &str, key: &[u8]) -> Option<Entitlement> {
    if token.len() > 4096 {
        return None;
    }
    let (body, sig) = token.split_once('.')?;
    let sig = b64url_decode(sig)?;
    let signed = format!("{DOMAIN}{body}");
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(signed.as_bytes(), &sig).ok()?;
    let e: Entitlement = serde_json::from_slice(&b64url_decode(body)?).ok()?;
    (e.v == 1).then_some(e)
}

fn public_key() -> Vec<u8> {
    b64url_decode(PUBLIC_KEY).unwrap_or_default()
}

// ---------- The session ----------

/// What the keychain holds.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub refresh: String,
    pub access: String,
    /// When the access token stops working (seconds since 1970, by this computer's clock).
    pub access_exp: u64,
    /// The session's id on the server. Entitlements are signed for it.
    pub sid: String,
    /// The last entitlement the server signed for this session.
    pub entitlement: Option<String>,
    /// The latest time this app has ever seen, from the clock or from the server.
    pub seen: u64,
}

/// What the gate says.
#[derive(Debug, Clone, PartialEq)]
pub enum Gate {
    /// Nobody is signed in.
    SignedOut,
    /// Signed in, but there is no entitlement that counts: none yet, or its time ran out.
    Unknown,
    /// Signed in on an account without Lifetime.
    Free { name: String },
    /// Signed in on Lifetime: the app is open.
    Open { name: String, brand: bool },
}

/// Decide from what is stored. Nothing here trusts a plain flag: it all comes from the signed
/// entitlement, which must be for this session and not past its date. Time is the later of the
/// clock and the latest time ever seen, so turning the clock back does not help.
pub fn decide(session: Option<&Session>, key: &[u8], clock: u64) -> Gate {
    let Some(s) = session else { return Gate::SignedOut };
    let Some(e) = s.entitlement.as_deref().and_then(|t| read_entitlement(t, key)) else { return Gate::Unknown };
    if e.sid != s.sid || s.sid.is_empty() || clock.max(s.seen) >= e.exp {
        return Gate::Unknown;
    }
    if e.lifetime && e.plan == "lifetime" { Gate::Open { name: e.name, brand: e.brand } } else { Gate::Free { name: e.name } }
}

/// Take a fresh entitlement from the server into the session. It must be signed, for this
/// session, and the answer to the question just asked.
pub fn accept(session: &mut Session, token: &str, nonce: &str, key: &[u8], clock: u64) -> Result<Entitlement, &'static str> {
    let e = read_entitlement(token, key).ok_or("not signed by Hatchling")?;
    if e.sid != session.sid {
        return Err("for another session");
    }
    if e.nonce != nonce {
        return Err("an old answer");
    }
    if e.exp <= e.iat {
        return Err("no time on it");
    }
    session.entitlement = Some(token.to_string());
    session.seen = session.seen.max(e.iat).max(clock);
    Ok(e)
}

// ---------- The keychain ----------

pub trait Vault: Send + Sync {
    fn load(&self) -> Result<Option<Vec<u8>>, String>;
    fn save(&self, value: &[u8]) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

/// The system's keychain.
pub struct Keychain {
    service: String,
    account: String,
}

impl Keychain {
    pub fn new(service: &str, account: &str) -> Self {
        Self { service: service.into(), account: account.into() }
    }
    fn entry(&self) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.service, &self.account).map_err(|e| e.to_string())
    }
}

impl Vault for Keychain {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        match self.entry()?.get_secret() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn save(&self, value: &[u8]) -> Result<(), String> {
        self.entry()?.set_secret(value).map_err(|e| e.to_string())
    }
    fn clear(&self) -> Result<(), String> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// A file only this user can read, in the app's own data folder.
///
/// Used on macOS instead of the Keychain. The free build is signed ad hoc, so its signature
/// changes with every release, and the Keychain asks "wants to use your confidential
/// information" after each update before the mascot can appear. A 0600 file in Application
/// Support is what command-line tools such as gh keep their tokens in.
pub struct FileVault {
    path: std::path::PathBuf,
}

impl FileVault {
    pub fn new(dir: &std::path::Path, service: &str, account: &str) -> Self {
        let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect::<String>();
        Self { path: dir.join("secrets").join(format!("{}.{}", clean(service), clean(account))) }
    }
}

impl Vault for FileVault {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(&self.path) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn save(&self, value: &[u8]) -> Result<(), String> {
        use std::io::Write;
        let dir = self.path.parent().ok_or("no folder")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let tmp = self.path.with_extension("tmp");
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(value).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
    fn clear(&self) -> Result<(), String> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Where secrets live: a private file on macOS (see FileVault), the system keychain elsewhere.
pub fn vault_for(app: &AppHandle, service: &str, account: &str) -> Box<dyn Vault> {
    if cfg!(target_os = "macos") {
        let dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("hatchling-desktop"));
        Box::new(FileVault::new(&dir, service, account))
    } else {
        Box::new(Keychain::new(service, account))
    }
}

pub fn load_session(vault: &dyn Vault) -> Option<Session> {
    let bytes = vault.load().ok()??;
    let s: Session = serde_json::from_slice(&bytes).ok()?;
    // Half a session is no session.
    (is_token_text(&s.refresh, 20, 200) && !s.sid.is_empty()).then_some(s)
}

pub fn save_session(vault: &dyn Vault, s: &Session) -> Result<(), String> {
    vault.save(&serde_json::to_vec(s).map_err(|e| e.to_string())?)
}

// ---------- Talking to the site ----------

/// The site. A development build can be pointed at a site running on this computer.
fn base() -> String {
    if cfg!(debug_assertions) {
        if let Ok(b) = std::env::var("HATCHLING_API_BASE") {
            let b = b.trim_end_matches('/').to_string();
            if b.starts_with("http://127.0.0.1:") || b.starts_with("http://localhost:") {
                return b;
            }
        }
    }
    SITE.to_string()
}

#[derive(Debug, PartialEq)]
enum NetError {
    /// The site could not be reached, or did not give a usable answer.
    Unreachable,
    /// The site says this session is over (signed out from the dashboard, or too old).
    Ended,
}

struct Reply {
    status: u16,
    body: Value,
}

fn http(method: &str, url: String, bearer: Option<&str>, form: Option<String>) -> Result<Reply, NetError> {
    // The same TLS provider the updater installs (ring). Installing it twice does no harm.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    tauri::async_runtime::block_on(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("HatchlingDesktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| NetError::Unreachable)?;
        let mut req = if method == "POST" { client.post(&url) } else { client.get(&url) };
        if let Some(t) = bearer {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        if let Some(f) = form {
            req = req.header("content-type", "application/x-www-form-urlencoded").body(f);
        }
        let res = req.send().await.map_err(|_| NetError::Unreachable)?;
        let status = res.status().as_u16();
        let body = res.json::<Value>().await.unwrap_or(Value::Null);
        Ok(Reply { status, body })
    })
}

struct Tokens {
    access: String,
    refresh: String,
    expires_in: u64,
    sid: String,
}

fn read_tokens(body: &Value) -> Option<Tokens> {
    let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
    let t = Tokens { access: s("access_token")?, refresh: s("refresh_token")?, expires_in: body.get("expires_in")?.as_u64()?, sid: s("session_id")? };
    (is_token_text(&t.access, 20, 200) && is_token_text(&t.refresh, 20, 200) && is_token_text(&t.sid, 8, 64)).then_some(t)
}

/// `POST /api/desktop/token`. A plain "no" from the site (400 with `invalid_grant`) ends the session.
fn token_request(form: String) -> Result<Tokens, NetError> {
    let r = http("POST", format!("{}/api/desktop/token", base()), None, Some(form))?;
    match r.status {
        200 => read_tokens(&r.body).ok_or(NetError::Unreachable),
        400 | 401 if r.body.get("error").and_then(Value::as_str) == Some("invalid_grant") => Err(NetError::Ended),
        _ => Err(NetError::Unreachable),
    }
}

// ---------- State ----------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    /// The browser is open and the app waits for it to come back.
    Waiting,
    /// The plan is being asked.
    Checking,
}

pub struct AccessState {
    vault: Box<dyn Vault>,
    session: Mutex<Option<Session>>,
    gate: Mutex<Gate>,
    /// The gate is open. Read on every command and in the cursor loop.
    open: AtomicBool,
    phase: Mutex<Phase>,
    /// A line for the sign-in window when something went wrong.
    message: Mutex<Option<String>>,
    /// Each sign-in attempt has a number; a newer one, or Cancel, ends the older.
    attempt: AtomicU64,
    /// One conversation with the site at a time.
    net: Mutex<()>,
    last_ok: Mutex<Option<Instant>>,
    last_try: Mutex<Option<Instant>>,
    /// The mascots saved on the account, from the last answer (with pictures, once a page asked
    /// for them). For the mascot switcher, which must open at once.
    saved: Mutex<Vec<SavedMascot>>,
}

fn access(app: &AppHandle) -> tauri::State<'_, AccessState> {
    app.state::<AccessState>()
}

/// Is the app open (signed in, on Lifetime, checked)?
pub fn unlocked(app: &AppHandle) -> bool {
    app.try_state::<AccessState>().is_some_and(|a| a.open.load(Ordering::SeqCst))
}

/// May the account hide the tag? Only the server can say so.
pub fn brand(app: &AppHandle) -> bool {
    app.try_state::<AccessState>().is_some_and(|a| matches!(&*a.gate.lock().unwrap(), Gate::Open { brand: true, .. }))
}

/// The name on the account, while somebody is signed in and the plan is known.
pub fn account_name(app: &AppHandle) -> Option<String> {
    match &*app.try_state::<AccessState>()?.gate.lock().unwrap() {
        Gate::Open { name, .. } | Gate::Free { name } => Some(name.clone()),
        _ => None,
    }
}

/// Somebody is signed in (whatever the plan).
pub fn signed_in(app: &AppHandle) -> bool {
    app.try_state::<AccessState>().is_some_and(|a| a.session.lock().unwrap().is_some())
}

/// What the pages are told.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// "signedOut", "waiting", "checking", "free", "open" or "offline".
    status: &'static str,
    name: Option<String>,
    message: Option<String>,
}

fn view(app: &AppHandle) -> View {
    let a = access(app);
    let gate = a.gate.lock().unwrap().clone();
    let phase = *a.phase.lock().unwrap();
    let message = a.message.lock().unwrap().clone();
    let name = match &gate {
        Gate::Open { name, .. } | Gate::Free { name } => Some(name.clone()),
        _ => None,
    };
    View { status: status_of(&gate, phase), name, message }
}

/// What the sign-in window shows. Right after a sign-in the gate still says signed out (no
/// plan has been read yet), so the check in progress wins over that. A Free account that is
/// asked again quietly keeps its pop-up.
fn status_of(gate: &Gate, phase: Phase) -> &'static str {
    match (gate, phase) {
        (Gate::Open { .. }, _) => "open",
        (Gate::Free { .. }, _) => "free",
        (_, Phase::Waiting) => "waiting",
        (_, Phase::Checking) => "checking",
        (Gate::SignedOut, Phase::Idle) => "signedOut",
        (Gate::Unknown, Phase::Idle) => "offline",
    }
}

/// The only commands a page may call while the gate is closed: what the sign-in window needs.
/// Every other command, the app's own and any added later, is refused until the gate opens.
pub const OPEN_WHILE_SIGNED_OUT: [&str; 7] = ["access_state", "access_sign_in", "access_cancel", "access_sign_out", "access_switch", "access_recheck", "open_link"];

/// Which commands a page may call. Open: all of them. Closed: only what the sign-in window needs.
pub fn allows(open: bool, command: &str) -> bool {
    open || OPEN_WHILE_SIGNED_OUT.contains(&command)
}

/// The mascot the website asks the app to show (`desktopMascotId`, set with "Use on Desktop"),
/// when it is one to switch to: a mascot id, not null, and not the one switched to last time.
/// The field may be missing, as older sites do not send it.
pub fn site_pick(field: Option<&Value>, last_applied: Option<&str>) -> Option<String> {
    let id = field?.as_str()?.trim().to_lowercase();
    (crate::config::is_mascot_id(&id) && last_applied != Some(id.as_str())).then_some(id)
}

/// The saved mascots in an answer of the site. Pictures only when they were asked for; a list
/// without them keeps the pictures already known.
fn read_saved(list: &[Value], known: &[SavedMascot]) -> Vec<SavedMascot> {
    list.iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.to_lowercase();
            crate::config::is_mascot_id(&id).then(|| {
                let thumbnail = m
                    .get("thumbnail")
                    .and_then(Value::as_str)
                    .filter(|t| t.starts_with("data:image/") && t.len() < 400_000)
                    .map(str::to_string)
                    .or_else(|| known.iter().find(|k| k.id == id).and_then(|k| k.thumbnail.clone()));
                SavedMascot { name: m.get("name").and_then(Value::as_str).unwrap_or("Mascot").chars().take(60).collect(), id, thumbnail }
            })
        })
        .take(100)
        .collect()
}

// ---------- The sign-in window ----------

pub fn show_gate(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(GATE) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let built = WebviewWindowBuilder::new(app, GATE, WebviewUrl::App("gate.html".into()))
        .title("Hatchling Desktop")
        .inner_size(400.0, 344.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .center()
        .visible(false)
        .background_color(tauri::window::Color(240, 238, 234, 255))
        .build();
    if let Ok(w) = built {
        // The page shows the window once it has drawn. This is the fallback.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            if !w.is_visible().unwrap_or(true) {
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
    }
}

/// Bring the sign-in window to the front when the browser hands back. Windows may refuse to
/// take the focus from the browser; then the taskbar button asks for attention instead.
fn front(app: &AppHandle) {
    show_gate(app);
    if let Some(w) = app.get_webview_window(GATE) {
        if !w.is_focused().unwrap_or(false) {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
}

fn gate_showing(app: &AppHandle) -> bool {
    app.get_webview_window(GATE).is_some_and(|w| w.is_visible().unwrap_or(false))
}

/// Work the gate out again from what is stored, and open or close the app to match.
fn apply(app: &AppHandle) {
    let a = access(app);
    let gate = decide(a.session.lock().unwrap().as_ref(), &public_key(), now());
    let open = matches!(gate, Gate::Open { .. });
    let changed = {
        let mut g = a.gate.lock().unwrap();
        let changed = *g != gate;
        *g = gate;
        changed
    };
    let was_open = a.open.swap(open, Ordering::SeqCst);
    if open && !was_open {
        if let Some(w) = app.get_webview_window(GATE) {
            let _ = w.close();
        }
        crate::show_pet(app);
    } else if !open && was_open {
        close_app(app);
    }
    let v = view(app);
    let _ = app.emit("access:state", &v);
    if changed || open != was_open {
        crate::account_changed(app);
    }
    if !open && !gate_showing(app) && (was_open || changed) {
        show_gate(app);
    }
}

/// The gate closed while the app was open (signed out, or the plan changed): everything stops.
fn close_app(app: &AppHandle) {
    for label in [SETTINGS, "lofi", "workbench"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.destroy();
        }
    }
    if let Some(w) = pet(app) {
        let _ = w.hide();
        let _ = app.emit_to(PET, "pet:visibility", false);
        // Start the mascot's page again: it stays empty until the gate opens. Music, timers
        // and anything half done end with the old page.
        let _ = w.eval("location.reload()");
    }
}

fn set_phase(app: &AppHandle, phase: Phase) {
    *access(app).phase.lock().unwrap() = phase;
    let _ = app.emit("access:state", view(app));
}

fn set_message(app: &AppHandle, message: Option<&str>) {
    *access(app).message.lock().unwrap() = message.map(str::to_string);
}

/// Forget the session on this computer.
fn forget(app: &AppHandle) {
    let a = access(app);
    let _ = a.vault.clear();
    *a.session.lock().unwrap() = None;
    *a.last_ok.lock().unwrap() = None;
}

/// Keep the session, in memory and in the keychain.
fn keep(app: &AppHandle, s: &Session) -> Result<(), String> {
    let a = access(app);
    save_session(a.vault.as_ref(), s)?;
    *a.session.lock().unwrap() = Some(s.clone());
    Ok(())
}

// ---------- Asking the plan ----------

/// Ask the site what this account may do, and store the signed answer. With `thumbs`, the
/// saved mascots come with their pictures. Returns the saved mascots.
fn check(app: &AppHandle, thumbs: bool) -> Result<Vec<Value>, NetError> {
    let a = access(app);
    let _one = a.net.lock().unwrap();
    *a.last_try.lock().unwrap() = Some(Instant::now());
    let Some(mut s) = a.session.lock().unwrap().clone() else { return Err(NetError::Ended) };
    let key = public_key();
    // The mascot the website asks for, if the answer says one.
    let mut site: Option<Value> = None;

    let refresh = |app: &AppHandle, s: &mut Session| -> Result<(), NetError> {
        let t = token_request(format!("grant_type=refresh_token&refresh_token={}", s.refresh))?;
        if t.sid != s.sid {
            return Err(NetError::Unreachable);
        }
        s.access = t.access;
        s.refresh = t.refresh;
        s.access_exp = now() + t.expires_in;
        // The old refresh token is used up: keep the new one before anything else.
        keep(app, s).map_err(|_| NetError::Unreachable)
    };

    let outcome = (|| {
        if s.access.is_empty() || s.access_exp <= now() + 60 {
            refresh(app, &mut s)?;
        }
        for round in 0..2 {
            let nonce = random_text().map_err(|_| NetError::Unreachable)?;
            let url = format!("{}/api/desktop/me?nonce={nonce}{}", base(), if thumbs { "&thumbs=1" } else { "" });
            let r = http("GET", url, Some(&s.access), None)?;
            match r.status {
                200 => {
                    let token = r.body.get("entitlement").and_then(Value::as_str).ok_or(NetError::Unreachable)?;
                    // An answer that is not signed for this session and this question is no answer.
                    accept(&mut s, token, &nonce, &key, now()).map_err(|_| NetError::Unreachable)?;
                    keep(app, &s).map_err(|_| NetError::Unreachable)?;
                    let mascots = r.body.get("mascots").and_then(Value::as_array).cloned().unwrap_or_default();
                    site = r.body.get("desktopMascotId").cloned();
                    return Ok(mascots);
                }
                401 if round == 0 => refresh(app, &mut s)?,
                401 => return Err(NetError::Ended),
                _ => return Err(NetError::Unreachable),
            }
        }
        Err(NetError::Unreachable)
    })();

    match &outcome {
        Ok(list) => {
            *a.last_ok.lock().unwrap() = Some(Instant::now());
            let mut saved = a.saved.lock().unwrap();
            *saved = read_saved(list, &saved);
            drop(saved);
            // Only on Lifetime: the mascot is the app's, and the app is open only on Lifetime.
            if matches!(decide(Some(&s), &key, now()), Gate::Open { .. }) {
                crate::site_mascot(app, site.as_ref());
            }
        }
        Err(NetError::Ended) => forget(app),
        Err(NetError::Unreachable) => {}
    }
    outcome
}

/// Ask the plan, showing "checking" while it runs (for at least `least`), then set the gate.
fn check_and_apply(app: &AppHandle, least: Duration) {
    set_phase(app, Phase::Checking);
    let started = Instant::now();
    let result = check(app, false);
    std::thread::sleep(least.saturating_sub(started.elapsed()));
    *access(app).phase.lock().unwrap() = Phase::Idle;
    match result {
        Ok(_) => set_message(app, None),
        Err(NetError::Ended) => set_message(app, Some("You were signed out. Sign in again.")),
        Err(NetError::Unreachable) => {}
    }
    apply(app);
}

// ---------- Signing in ----------

enum Callback {
    Code(String),
    Denied,
    /// Not the answer to this sign-in (a wrong state, another path): keep waiting.
    Other,
}

/// Read the browser's request to the loopback port.
fn read_callback(url: &str, state: &str) -> Callback {
    let Some(query) = url.strip_prefix("/callback?") else { return Callback::Other };
    let mut found = (None, None, None);
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("code", v)) => found.0 = Some(v),
            Some(("state", v)) => found.1 = Some(v),
            Some(("error", v)) => found.2 = Some(v),
            _ => {}
        }
    }
    // The state proves the request comes from the page this app opened.
    if found.1 != Some(state) {
        return Callback::Other;
    }
    match found {
        (Some(code), _, None) if code.starts_with("hdc_") && is_token_text(code, 40, 80) => Callback::Code(code.to_string()),
        (_, _, Some(_)) => Callback::Denied,
        _ => Callback::Other,
    }
}

fn redirect(request: tiny_http::Request, result: &str) {
    let to = format!("{}/desktop/connected?result={result}", base());
    let response = tiny_http::Response::from_string("")
        .with_status_code(302)
        .with_header(tiny_http::Header::from_bytes("location", to).unwrap())
        .with_header(tiny_http::Header::from_bytes("cache-control", "no-store").unwrap());
    let _ = request.respond(response);
}

fn sign_in(app: &AppHandle) -> Result<(), String> {
    let a = access(app);
    let attempt = a.attempt.fetch_add(1, Ordering::SeqCst) + 1;
    let verifier = random_text()?;
    let login_state = random_text()?;
    let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|_| "Could not listen for the browser on this computer.".to_string())?;
    let port = server.server_addr().to_ip().map(|a| a.port()).ok_or("Could not listen for the browser on this computer.")?;
    let url = format!(
        "{}/desktop/connect?port={port}&state={login_state}&code_challenge={}&device={}",
        base(),
        challenge_of(&verifier),
        percent(&device_name())
    );
    open_browser(app, &url)?;
    set_message(app, None);
    set_phase(app, Phase::Waiting);

    let app = app.clone();
    std::thread::spawn(move || {
        let a = access(&app);
        let deadline = Instant::now() + SIGN_IN_WAIT;
        let mut message: Option<&str> = Some("That took too long. Try again.");
        let mut session = None;
        // The browser came back (allowed, cancelled or failed), so the window may step forward.
        let mut answered = false;
        while Instant::now() < deadline && a.attempt.load(Ordering::SeqCst) == attempt {
            let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(400)) else { continue };
            if *request.method() != tiny_http::Method::Get {
                let _ = request.respond(tiny_http::Response::empty(405));
                continue;
            }
            match read_callback(request.url(), &login_state) {
                Callback::Other => {
                    let _ = request.respond(tiny_http::Response::empty(404));
                }
                Callback::Denied => {
                    answered = true;
                    redirect(request, "denied");
                    message = Some("Sign-in was cancelled.");
                    break;
                }
                Callback::Code(code) => {
                    answered = true;
                    match token_request(format!("grant_type=authorization_code&code={code}&code_verifier={verifier}")) {
                        Ok(t) => {
                            redirect(request, "ok");
                            session = Some(Session { refresh: t.refresh, access: t.access, access_exp: now() + t.expires_in, sid: t.sid, entitlement: None, seen: now() });
                            message = None;
                        }
                        Err(_) => {
                            redirect(request, "error");
                            message = Some("Sign-in did not finish. Try again.");
                        }
                    }
                    break;
                }
            }
        }
        drop(server);
        if a.attempt.load(Ordering::SeqCst) != attempt {
            return; // cancelled, or a newer attempt is running
        }
        *a.phase.lock().unwrap() = Phase::Idle;
        match session {
            Some(s) => {
                if keep(&app, &s).is_err() {
                    // Not kept safely: do not stay signed in half way.
                    let _ = http("POST", format!("{}/api/desktop/signout", base()), None, Some(format!("token={}", s.refresh)));
                    set_message(&app, Some("Could not keep your sign-in on this computer."));
                    apply(&app);
                    return;
                }
                // Back from the browser: the window comes to the front and shows the check.
                front(&app);
                check_and_apply(&app, CHECK_SHOWN);
            }
            None => {
                set_message(&app, message);
                apply(&app);
                if answered {
                    front(&app);
                }
            }
        }
    });
    Ok(())
}

fn open_browser(app: &AppHandle, url: &str) -> Result<(), String> {
    // Development builds can write the address to a file, for tests that play the browser.
    if cfg!(debug_assertions) {
        if let Ok(file) = std::env::var("HATCHLING_SIGNIN_URL_FILE") {
            return std::fs::write(file, url).map_err(|e| e.to_string());
        }
    }
    app.opener().open_url(url, None::<&str>).map_err(|_| "Could not open your browser.".to_string())
}

/// Sign out: on the site (so the tokens stop working) and on this computer.
pub fn sign_out(app: &AppHandle) {
    let a = access(app);
    a.attempt.fetch_add(1, Ordering::SeqCst);
    *a.phase.lock().unwrap() = Phase::Idle;
    let token = a.session.lock().unwrap().as_ref().map(|s| s.refresh.clone());
    forget(app);
    // Tell the site first, so the tokens stop working whatever happens to the windows next.
    if let Some(token) = token {
        std::thread::spawn(move || {
            let _ = http("POST", format!("{}/api/desktop/signout", base()), None, Some(format!("token={token}")));
        });
    }
    set_message(app, None);
    apply(app);
}

// ---------- Commands ----------

#[tauri::command]
pub fn access_state(app: AppHandle) -> View {
    view(&app)
}

#[tauri::command]
pub fn access_sign_in(app: AppHandle) -> Result<(), String> {
    sign_in(&app)
}

// These two may open the sign-in window. A window cannot be made from inside a plain command
// on Windows (the command holds the thread the new window needs), so they work on their own thread.

/// Stop waiting for the browser.
#[tauri::command]
pub fn access_cancel(app: AppHandle) {
    std::thread::spawn(move || {
        let a = access(&app);
        a.attempt.fetch_add(1, Ordering::SeqCst);
        *a.phase.lock().unwrap() = Phase::Idle;
        set_message(&app, None);
        apply(&app);
    });
}

#[tauri::command]
pub fn access_sign_out(app: AppHandle) {
    std::thread::spawn(move || sign_out(&app));
}

/// "Use another account": sign out, then open the browser for a new sign-in.
#[tauri::command]
pub fn access_switch(app: AppHandle) {
    std::thread::spawn(move || {
        sign_out(&app);
        if let Err(e) = sign_in(&app) {
            set_message(&app, Some(&e));
            apply(&app);
        }
    });
}

/// Ask the plan again now (the sign-in window does, when it comes back to the front).
#[tauri::command]
pub fn access_recheck(app: AppHandle) {
    let a = access(&app);
    let recent = a.last_try.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(8));
    if recent || a.session.lock().unwrap().is_none() || *a.phase.lock().unwrap() != Phase::Idle {
        return;
    }
    std::thread::spawn(move || check_and_apply(&app, Duration::ZERO));
}

/// A saved mascot of the account, for the settings window and the mascot switcher.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SavedMascot {
    id: String,
    name: String,
    thumbnail: Option<String>,
}

/// The mascots saved on the account, with pictures. Asked from the site each time.
#[tauri::command]
pub async fn access_mascots(app: AppHandle) -> Result<Vec<SavedMascot>, String> {
    let app2 = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || check(&app2, true)).await.map_err(|e| e.to_string())?;
    apply(&app);
    result.map_err(|_| "Could not reach get-hatchling.com. Check your connection and try again.".to_string())?;
    Ok(access(&app).saved.lock().unwrap().clone())
}

/// The saved mascots as last heard from the site, at once and without asking it again.
#[tauri::command]
pub fn access_saved(app: AppHandle) -> Vec<SavedMascot> {
    access(&app).saved.lock().unwrap().clone()
}

// ---------- Start ----------

/// Read the stored session (keychain, or a private file on macOS) and set the gate. Call before any window shows.
pub fn init(app: &AppHandle) {
    let vault = vault_for(app, KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT);
    let session = load_session(vault.as_ref());
    let gate = decide(session.as_ref(), &public_key(), now());
    app.manage(AccessState {
        vault,
        open: AtomicBool::new(matches!(gate, Gate::Open { .. })),
        session: Mutex::new(session),
        gate: Mutex::new(gate),
        phase: Mutex::new(Phase::Idle),
        message: Mutex::new(None),
        attempt: AtomicU64::new(0),
        net: Mutex::new(()),
        last_ok: Mutex::new(None),
        last_try: Mutex::new(None),
        saved: Mutex::new(Vec::new()),
    });
}

/// Ask the plan at the start and then every few hours, keep the latest time seen, and keep
/// the mascot's window hidden while the gate is closed.
pub fn spawn(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let a = access(&app);
        if a.session.lock().unwrap().is_some() {
            // The first check does not show "checking" over an app that is already open.
            if unlocked(&app) {
                let _ = check(&app, false);
                apply(&app);
            } else {
                check_and_apply(&app, Duration::ZERO);
            }
        }
        let mut ticks = 0u64;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            ticks += 1;
            if !unlocked(&app) && pet(&app).is_some_and(|w| w.is_visible().unwrap_or(false)) {
                if let Some(w) = pet(&app) {
                    let _ = w.hide();
                }
            }
            if ticks % 15 != 0 {
                continue;
            }
            // Every half minute: the time seen, the entitlement's date, and whether to ask again.
            let has_session = {
                let mut guard = a.session.lock().unwrap();
                if let Some(s) = guard.as_mut() {
                    let t = now();
                    if t > s.seen + 3600 {
                        s.seen = t;
                        let _ = save_session(a.vault.as_ref(), s);
                    }
                }
                guard.is_some()
            };
            apply(&app);
            if !has_session || *a.phase.lock().unwrap() != Phase::Idle {
                continue;
            }
            let since_ok = a.last_ok.lock().unwrap().map(|t| t.elapsed());
            let since_try = a.last_try.lock().unwrap().map(|t| t.elapsed()).unwrap_or(Duration::MAX);
            let due = if unlocked(&app) {
                since_ok.is_none_or(|t| t >= RECHECK) && since_try >= RETRY
            } else {
                since_try >= if gate_showing(&app) { RETRY_AT_GATE } else { RETRY }
            };
            if due {
                let was_open = unlocked(&app);
                let result = check(&app, false);
                if result == Err(NetError::Ended) && was_open {
                    set_message(&app, Some("You were signed out. Sign in again."));
                }
                apply(&app);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const T0: u64 = 1_797_422_400; // 16 December 2026
    const WEEK: u64 = 7 * 24 * 3600;

    fn pair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    fn sign(pair: &Ed25519KeyPair, json: &Value) -> String {
        let body = b64url(json.to_string().as_bytes());
        let sig = pair.sign(format!("{DOMAIN}{body}").as_bytes());
        format!("{body}.{}", b64url(sig.as_ref()))
    }

    fn entitlement(plan: &str, sid: &str, nonce: &str, iat: u64) -> Value {
        serde_json::json!({ "v": 1, "sub": "user-1", "sid": sid, "plan": plan, "lifetime": plan == "lifetime", "brand": false, "name": "Asha", "iat": iat, "exp": iat + WEEK, "nonce": nonce })
    }

    fn session(sid: &str) -> Session {
        Session { refresh: "hdr_".to_string() + &"r".repeat(43), access: "hda_".to_string() + &"a".repeat(43), access_exp: T0 + 3600, sid: sid.into(), entitlement: None, seen: T0 }
    }

    #[derive(Default)]
    struct MemoryVault(Mutex<Option<Vec<u8>>>);
    impl Vault for MemoryVault {
        fn load(&self) -> Result<Option<Vec<u8>>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save(&self, value: &[u8]) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(value.to_vec());
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    #[test]
    fn base64url_goes_both_ways() {
        for len in 0..40usize {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + len * 11) as u8).collect();
            let text = b64url(&bytes);
            assert!(!text.contains('=') && !text.contains('+') && !text.contains('/'));
            assert_eq!(b64url_decode(&text).unwrap(), bytes);
        }
        assert_eq!(b64url(b"hello"), "aGVsbG8");
        assert!(b64url_decode("a").is_none() && b64url_decode("ab+d").is_none() && b64url_decode("ab=d").is_none());
        // RFC 7636, appendix B.
        assert_eq!(challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn the_key_in_the_app_is_a_real_key() {
        assert_eq!(public_key().len(), 32);
    }

    /// An entitlement signed by the site's own code (src/lib/desktop/tokens.ts, with the seed
    /// of 32 sevens the site's tests use) reads here, so both sides agree on the format.
    #[test]
    fn an_entitlement_signed_by_the_site_reads_here() {
        let key = pair(7);
        let e = read_entitlement(SITE_SIGNED.trim(), key.public_key().as_ref()).expect("signed by the site's code");
        assert_eq!((e.sub.as_str(), e.sid.as_str(), e.plan.as_str(), e.lifetime, e.brand), ("user-1", "session-1", "lifetime", true, true));
        assert_eq!((e.name.as_str(), e.iat, e.exp, e.nonce.as_str()), ("Asha K", T0, T0 + WEEK, "nnnnnnnnnnnnnnnnnnnnnn"));
        assert!(read_entitlement(SITE_SIGNED.trim(), pair(8).public_key().as_ref()).is_none());
    }
    const SITE_SIGNED: &str = include_str!("access_fixture.txt");

    #[test]
    fn only_the_servers_signature_counts() {
        let (key, other) = (pair(7), pair(8));
        let public = key.public_key().as_ref();
        let free = entitlement("free", "s1", "n1", T0);
        let token = sign(&key, &free);
        assert_eq!(read_entitlement(&token, public).unwrap().plan, "free");

        // A Free account edits its entitlement to say Lifetime and keeps the old signature.
        let (_, sig) = token.split_once('.').unwrap();
        let forged = format!("{}.{sig}", b64url(entitlement("lifetime", "s1", "n1", T0).to_string().as_bytes()));
        assert!(read_entitlement(&forged, public).is_none());
        // It signs it with a key of its own.
        assert!(read_entitlement(&sign(&other, &entitlement("lifetime", "s1", "n1", T0)), public).is_none());
        // No signature, an empty one, nonsense, something huge.
        for bad in [format!("{}.", b64url(b"{}")), "nonsense".to_string(), String::new(), ".".to_string(), "a".repeat(5000)] {
            assert!(read_entitlement(&bad, public).is_none());
        }
        // Signed, but not this version of the format.
        let mut v2 = entitlement("lifetime", "s1", "n1", T0);
        v2["v"] = 2.into();
        assert!(read_entitlement(&sign(&key, &v2), public).is_none());
    }

    #[test]
    fn nobody_signed_in_is_signed_out() {
        assert_eq!(decide(None, pair(7).public_key().as_ref(), T0), Gate::SignedOut);
        // Signed in, nothing signed yet: not open.
        assert_eq!(decide(Some(&session("s1")), pair(7).public_key().as_ref(), T0), Gate::Unknown);
    }

    #[test]
    fn lifetime_opens_and_free_does_not() {
        let key = pair(7);
        let public = key.public_key().as_ref();
        let mut s = session("s1");
        s.entitlement = Some(sign(&key, &entitlement("lifetime", "s1", "n1", T0)));
        assert_eq!(decide(Some(&s), public, T0 + 60), Gate::Open { name: "Asha".into(), brand: false });
        s.entitlement = Some(sign(&key, &entitlement("free", "s1", "n1", T0)));
        assert_eq!(decide(Some(&s), public, T0 + 60), Gate::Free { name: "Asha".into() });
        // "lifetime": true on a plan that is not lifetime does not open either.
        let mut odd = entitlement("free", "s1", "n1", T0);
        odd["lifetime"] = true.into();
        s.entitlement = Some(sign(&key, &odd));
        assert_eq!(decide(Some(&s), public, T0 + 60), Gate::Free { name: "Asha".into() });
    }

    #[test]
    fn the_tag_can_be_hidden_only_when_the_server_says_so() {
        let key = pair(7);
        let mut e = entitlement("lifetime", "s1", "n1", T0);
        let mut s = session("s1");
        s.entitlement = Some(sign(&key, &e));
        assert!(matches!(decide(Some(&s), key.public_key().as_ref(), T0), Gate::Open { brand: false, .. }));
        e["brand"] = true.into();
        s.entitlement = Some(sign(&key, &e));
        assert!(matches!(decide(Some(&s), key.public_key().as_ref(), T0), Gate::Open { brand: true, .. }));
    }

    #[test]
    fn an_entitlement_for_another_session_does_not_count() {
        let key = pair(7);
        let public = key.public_key().as_ref();
        // A friend on Lifetime sends over their entitlement. It is signed, but not for this session.
        let theirs = sign(&key, &entitlement("lifetime", "their-session", "n1", T0));
        let mut s = session("my-session");
        assert_eq!(accept(&mut s, &theirs, "n1", public, T0), Err("for another session"));
        assert!(s.entitlement.is_none());
        // Pasted straight into the keychain, it still does not open the app.
        s.entitlement = Some(theirs);
        assert_eq!(decide(Some(&s), public, T0), Gate::Unknown);
    }

    #[test]
    fn an_old_answer_played_back_does_not_count() {
        let key = pair(7);
        let public = key.public_key().as_ref();
        let mut s = session("s1");
        // The answer from last month, when the account was on Lifetime, played back by a proxy.
        let old = sign(&key, &entitlement("lifetime", "s1", "the-old-question", T0 - 30 * 86400));
        assert_eq!(accept(&mut s, &old, "todays-question", public, T0), Err("an old answer"));
        assert!(s.entitlement.is_none());
        let fresh = sign(&key, &entitlement("free", "s1", "todays-question", T0));
        assert_eq!(accept(&mut s, &fresh, "todays-question", public, T0).unwrap().plan, "free");
        assert_eq!(decide(Some(&s), public, T0), Gate::Free { name: "Asha".into() });
    }

    #[test]
    fn offline_the_last_answer_counts_for_seven_days() {
        let key = pair(7);
        let public = key.public_key().as_ref();
        let mut s = session("s1");
        accept(&mut s, &sign(&key, &entitlement("lifetime", "s1", "n1", T0)), "n1", public, T0).unwrap();
        // The network is blocked from now on.
        assert!(matches!(decide(Some(&s), public, T0 + 6 * 86400), Gate::Open { .. }));
        assert!(matches!(decide(Some(&s), public, T0 + WEEK - 1), Gate::Open { .. }));
        // The grace ends: closed until the site can be asked again.
        assert_eq!(decide(Some(&s), public, T0 + WEEK), Gate::Unknown);
        assert_eq!(decide(Some(&s), public, T0 + 30 * 86400), Gate::Unknown);
    }

    #[test]
    fn turning_the_clock_back_does_not_stretch_the_grace() {
        let key = pair(7);
        let public = key.public_key().as_ref();
        let mut s = session("s1");
        accept(&mut s, &sign(&key, &entitlement("lifetime", "s1", "n1", T0)), "n1", public, T0).unwrap();
        // The app ran on day 8 and wrote down the time it saw.
        s.seen = T0 + 8 * 86400;
        // The clock goes back to day 1.
        assert_eq!(decide(Some(&s), public, T0 + 86400), Gate::Unknown);
        // The clock was wrong (a year behind) when the answer came: the server's time counts.
        let mut t = session("s1");
        t.seen = 0;
        accept(&mut t, &sign(&key, &entitlement("lifetime", "s1", "n1", T0)), "n1", public, T0 - 365 * 86400).unwrap();
        assert_eq!(t.seen, T0);
    }

    #[test]
    fn the_session_is_kept_whole_and_forgotten_whole() {
        let vault = MemoryVault::default();
        assert!(load_session(&vault).is_none());
        let mut s = session("s1");
        s.entitlement = Some("abc.def".into());
        save_session(&vault, &s).unwrap();
        assert_eq!(load_session(&vault), Some(s.clone()));
        // Small enough for Windows Credential Manager (2560 bytes), with room for a long entitlement.
        s.entitlement = Some("e".repeat(900));
        assert!(serde_json::to_vec(&s).unwrap().len() < 1500);
        vault.clear().unwrap();
        assert!(load_session(&vault).is_none());
        // Rubbish, or a session with no refresh token, is no session.
        vault.save(b"not json").unwrap();
        assert!(load_session(&vault).is_none());
        vault.save(br#"{"refresh":"","sid":"s1"}"#).unwrap();
        assert!(load_session(&vault).is_none());
        vault.save(br#"{"refresh":"hdr_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","sid":""}"#).unwrap();
        assert!(load_session(&vault).is_none());
    }

    #[test]
    fn the_window_shows_the_check_right_after_a_sign_in() {
        let free = Gate::Free { name: "A".into() };
        let open = Gate::Open { name: "A".into(), brand: false };
        // Signed in a moment ago: no plan is known yet, and the check is running.
        assert_eq!(status_of(&Gate::SignedOut, Phase::Checking), "checking");
        assert_eq!(status_of(&Gate::Unknown, Phase::Checking), "checking");
        assert_eq!(status_of(&Gate::SignedOut, Phase::Waiting), "waiting");
        assert_eq!(status_of(&Gate::SignedOut, Phase::Idle), "signedOut");
        assert_eq!(status_of(&Gate::Unknown, Phase::Idle), "offline");
        // A quiet re-check does not flicker the Free pop-up or the open app.
        assert_eq!(status_of(&free, Phase::Checking), "free");
        assert_eq!(status_of(&free, Phase::Idle), "free");
        assert_eq!(status_of(&open, Phase::Checking), "open");
    }

    /// The private file the Mac build keeps secrets in: saved, read back, replaced and forgotten.
    #[test]
    fn a_file_vault_keeps_replaces_and_forgets_a_secret() {
        let dir = std::env::temp_dir().join(format!("hatchling-vault-{}", std::process::id()));
        let v = FileVault::new(&dir, "com.get-hatchling.desktop", "session/../x");
        assert_eq!(v.load().unwrap(), None);
        v.save(b"first").unwrap();
        assert_eq!(v.load().unwrap().as_deref(), Some(&b"first"[..]));
        v.save(b"second").unwrap();
        assert_eq!(v.load().unwrap().as_deref(), Some(&b"second"[..]));
        // The account name cannot climb out of the secrets folder.
        assert_eq!(v.path.parent(), Some(dir.join("secrets").as_path()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&v.path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        v.clear().unwrap();
        v.clear().unwrap();
        assert_eq!(v.load().unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The real keychain of this computer, under a name only this test uses.
    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn the_system_keychain_keeps_and_forgets_a_session() {
        let vault = Keychain::new("com.get-hatchling.desktop.test", &format!("test-{}", std::process::id()));
        vault.clear().unwrap();
        assert!(load_session(&vault).is_none());
        let mut s = session("s1");
        s.entitlement = Some(sign(&pair(7), &entitlement("lifetime", "s1", "n1", T0)));
        save_session(&vault, &s).unwrap();
        assert_eq!(load_session(&vault), Some(s.clone()));
        s.seen += 5;
        save_session(&vault, &s).unwrap();
        assert_eq!(load_session(&vault).unwrap().seen, s.seen);
        vault.clear().unwrap();
        assert!(load_session(&vault).is_none());
        vault.clear().unwrap(); // clearing nothing is fine
    }

    #[test]
    fn a_closed_gate_refuses_everything_but_signing_in() {
        for cmd in ["get_settings", "feed_stage", "feed_run", "set_mascot", "play_move", "bench_start", "lofi_player", "set_hit_mask", "set_hide_tag", "access_mascots", "new_hook_token", "lofi_player_open"] {
            assert!(!allows(false, cmd), "{cmd}");
            assert!(allows(true, cmd));
        }
        for cmd in ["access_state", "access_sign_in", "access_cancel", "access_sign_out", "access_switch", "access_recheck", "open_link"] {
            assert!(allows(false, cmd), "{cmd}");
        }
    }

    #[test]
    fn reminders_focus_the_summary_and_the_switcher_are_refused_while_signed_out() {
        let new = [
            "reminders_list",
            "reminder_add",
            "reminder_update",
            "reminder_delete",
            "reminder_snooze",
            "reminder_done",
            "reminder_seen",
            "reminders_pending",
            "focus_state",
            "focus_do",
            "summary_today",
            "daily_music",
            "set_planner",
            "settings_section",
            "access_saved",
        ];
        for cmd in new {
            assert!(!allows(false, cmd), "{cmd} must be refused while signed out");
            assert!(allows(true, cmd), "{cmd} works on Lifetime");
            assert!(!OPEN_WHILE_SIGNED_OUT.contains(&cmd));
        }
        // And lib.rs registers each of them, so none is left out of the list above by mistake.
        let lib = include_str!("lib.rs");
        let list = lib.split("generate_handler![").nth(1).and_then(|rest| rest.split(']').next()).expect("the command list");
        let registered: Vec<&str> = list.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()).map(|w| w.rsplit("::").next().unwrap()).collect();
        for cmd in new {
            assert!(registered.contains(&cmd), "{cmd} is registered");
        }
    }

    #[test]
    fn the_website_mascot_is_switched_to_once() {
        let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let other = "1f8fad5b-d9cb-469f-a165-70867728950e";
        let v = |s: &str| Value::String(s.into());
        // Missing, null, or not an id: nothing happens.
        assert_eq!(site_pick(None, None), None);
        assert_eq!(site_pick(Some(&Value::Null), None), None);
        assert_eq!(site_pick(Some(&v("not an id")), None), None);
        assert_eq!(site_pick(Some(&serde_json::json!(42)), None), None);
        // New: switch. The same again: nothing, so the user's own pick in the app wins.
        assert_eq!(site_pick(Some(&v(id)), None).as_deref(), Some(id));
        assert_eq!(site_pick(Some(&v(id)), Some(id)), None);
        assert_eq!(site_pick(Some(&v(&id.to_uppercase())), Some(id)), None, "the same id in capitals is the same");
        // The website asks for another one: switch again.
        assert_eq!(site_pick(Some(&v(other)), Some(id)).as_deref(), Some(other));
    }

    #[test]
    fn saved_mascots_keep_their_pictures_between_answers() {
        let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let with = serde_json::json!([{ "id": id, "name": "Pip", "thumbnail": "data:image/png;base64,AAAA" }]);
        let first = read_saved(with.as_array().unwrap(), &[]);
        assert_eq!(first[0].thumbnail.as_deref(), Some("data:image/png;base64,AAAA"));
        let without = serde_json::json!([{ "id": id, "name": "Pip" }, { "id": "bad", "name": "X" }]);
        let second = read_saved(without.as_array().unwrap(), &first);
        assert_eq!(second, first, "the picture stays; a bad id is left out");
    }

    #[test]
    fn the_browser_comes_back_with_a_code_only_for_the_right_state() {
        let code = format!("hdc_{}", "c".repeat(43));
        assert!(matches!(read_callback(&format!("/callback?code={code}&state=abc"), "abc"), Callback::Code(c) if c == code));
        assert!(matches!(read_callback(&format!("/callback?state=abc&code={code}"), "abc"), Callback::Code(_)));
        // Another page on this computer guesses the port but not the state.
        assert!(matches!(read_callback(&format!("/callback?code={code}&state=guess"), "abc"), Callback::Other));
        assert!(matches!(read_callback(&format!("/callback?code={code}"), "abc"), Callback::Other));
        assert!(matches!(read_callback("/callback?error=access_denied&state=abc", "abc"), Callback::Denied));
        assert!(matches!(read_callback("/callback?error=access_denied&state=nope", "abc"), Callback::Other));
        assert!(matches!(read_callback("/callback?code=hdc_short&state=abc", "abc"), Callback::Other));
        assert!(matches!(read_callback("/callback?code=hdc_cccccccccccccccccccccccccccccccccccc%0d%0acccc&state=abc", "abc"), Callback::Other));
        assert!(matches!(read_callback("/favicon.ico", "abc"), Callback::Other));
        assert!(matches!(read_callback(&format!("/other?code={code}&state=abc"), "abc"), Callback::Other));
    }

    #[test]
    fn tokens_from_the_site_are_read_strictly() {
        let good = serde_json::json!({ "access_token": format!("hda_{}", "a".repeat(43)), "refresh_token": format!("hdr_{}", "r".repeat(43)), "expires_in": 3600, "session_id": "00000000-0000-4000-8000-000000000001", "token_type": "Bearer" });
        let t = read_tokens(&good).unwrap();
        assert_eq!((t.expires_in, t.sid.as_str()), (3600, "00000000-0000-4000-8000-000000000001"));
        for missing in ["access_token", "refresh_token", "expires_in", "session_id"] {
            let mut bad = good.clone();
            bad.as_object_mut().unwrap().remove(missing);
            assert!(read_tokens(&bad).is_none(), "{missing}");
        }
        let mut odd = good.clone();
        odd["refresh_token"] = "has spaces & things".into();
        assert!(read_tokens(&odd).is_none());
    }

    #[test]
    fn text_for_addresses_is_escaped() {
        assert_eq!(percent("Asha's PC #1"), "Asha%27s%20PC%20%231");
        assert!(is_token_text("abc-DEF_123", 3, 20) && !is_token_text("ab", 3, 20) && !is_token_text("a b c", 3, 20) && !is_token_text("a&b=c", 3, 20));
    }
}
