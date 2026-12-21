//! Signing in with an emailed code, which the app needs before Fren can be used, and the daily beat that counts the
//! installs opened, with no one's address or words in it. `UKOO_ACCOUNTS` points both at another server, to try them.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

const SERVER: &str = "https://ukoo.network";
const KEPT: &str = "account.json";
/// After start, so the beat never slows Fren's own start; then it looks each hour whether today's has gone.
const FIRST_BEAT: Duration = Duration::from_secs(20);
const LOOK: Duration = Duration::from_secs(60 * 60);
const OFFLINE: &str = "Ukoo can't reach the internet. Check your connection and try again.";

#[cfg(target_os = "macos")]
const OS: &str = "mac";
#[cfg(windows)]
const OS: &str = "windows";
#[cfg(target_os = "linux")]
const OS: &str = "linux";

/// What's kept in the app's config folder: the install's own random id, and who's signed in.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Kept {
    install: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    /// The UTC day of the last beat the server took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    beat: Option<String>,
}

impl Kept {
    fn fresh(install: String) -> Kept {
        Kept { install, ..Kept::default() }
    }

    fn signed_in(&self) -> bool {
        self.email.is_some() && self.token.is_some()
    }

    fn beat_due(&self, today: &str) -> bool {
        self.beat.as_deref() != Some(today)
    }
}

/// 22 URL-safe characters, as the server takes an install id: 132 random bits.
pub fn is_install(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn new_install() -> Result<String> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bytes = [0u8; 22];
    rustls::crypto::ring::default_provider().secure_random.fill(&mut bytes).map_err(|_| anyhow::anyhow!("no random bytes"))?;
    Ok(bytes.iter().map(|b| ALPHABET[(*b & 63) as usize] as char).collect())
}

/// The server's words for a refusal, or the line for no connection.
pub fn refusal(status: Option<u16>, body: &Value) -> String {
    match (status, body["error"].as_str()) {
        (Some(_), Some(error)) => error.to_string(),
        (Some(_), None) => "Something went wrong on our side. Try again in a minute.".into(),
        (None, _) => OFFLINE.into(),
    }
}

pub fn clean_email(email: &str) -> Option<String> {
    let email = email.trim().to_lowercase();
    let (name, domain) = email.split_once('@')?;
    let ok = !name.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') && !domain.contains('@');
    (ok && email.len() <= 254 && !email.contains(char::is_whitespace)).then_some(email)
}

#[derive(Default)]
pub struct Account {
    /// Held while the kept file is read and written.
    kept: Mutex<Option<Kept>>,
}

fn path(app: &AppHandle) -> Result<PathBuf> {
    Ok(app.path().app_config_dir()?.join(KEPT))
}

fn read(path: &Path) -> Option<Kept> {
    fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Kept>(&bytes).ok()).filter(|kept| is_install(&kept.install))
}

fn write(path: &Path, kept: &Kept) -> Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let part = path.with_extension("part");
    fs::write(&part, serde_json::to_vec(kept)?).with_context(|| format!("can't write {}", part.display()))?;
    // The token is only the computer's user's to read.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&part, path).with_context(|| format!("can't put {} in place", path.display()))
}

impl Account {
    /// What's kept, made with a new install id the first time.
    fn kept(&self, app: &AppHandle) -> Result<Kept> {
        let mut held = self.kept.lock().unwrap();
        if let Some(kept) = held.as_ref() {
            return Ok(kept.clone());
        }
        let path = path(app)?;
        let kept = match read(&path) {
            Some(kept) => kept,
            None => {
                let kept = Kept::fresh(new_install()?);
                write(&path, &kept)?;
                kept
            }
        };
        *held = Some(kept.clone());
        Ok(kept)
    }

    fn change(&self, app: &AppHandle, how: impl FnOnce(&mut Kept)) -> Result<Kept> {
        let mut kept = self.kept(app)?;
        how(&mut kept);
        write(&path(app)?, &kept)?;
        *self.kept.lock().unwrap() = Some(kept.clone());
        Ok(kept)
    }
}

fn server() -> String {
    std::env::var("UKOO_ACCOUNTS").unwrap_or_else(|_| SERVER.into())
}

fn client() -> reqwest::Client {
    // The updater's TLS has no provider of its own; whichever installs ring first, the other finds it.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        rustls::crypto::ring::default_provider().install_default().ok();
    }
    reqwest::Client::builder().timeout(Duration::from_secs(20)).build().expect("a web client with no settings builds")
}

/// POSTs `body`, giving back the status and the answer's JSON, or no status when the server can't be reached.
async fn post(route: &str, body: Value, token: Option<&str>) -> (Option<u16>, Value) {
    let mut request = client().post(format!("{}{route}", server())).json(&body);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    match request.send().await {
        Ok(answer) => {
            let status = answer.status().as_u16();
            (Some(status), answer.json().await.unwrap_or(Value::Null))
        }
        Err(_) => (None, Value::Null),
    }
}

fn said(kept: &Kept) -> Value {
    json!({ "email": if kept.signed_in() { kept.email.clone() } else { None } })
}

#[tauri::command]
pub fn account(app: AppHandle) -> Result<Value, String> {
    app.state::<Account>().kept(&app).map(|kept| said(&kept)).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn send_code(email: String) -> Result<(), String> {
    let email = clean_email(&email).ok_or("That email doesn't look right.")?;
    match post("/api/code", json!({ "email": email }), None).await {
        (Some(200), _) => Ok(()),
        (status, body) => Err(refusal(status, &body)),
    }
}

#[tauri::command]
pub async fn check_code(app: AppHandle, email: String, code: String) -> Result<Value, String> {
    let email = clean_email(&email).ok_or("That email doesn't look right.")?;
    let install = app.state::<Account>().kept(&app).map_err(|e| e.to_string())?.install;
    match post("/api/code/check", json!({ "email": email, "code": code, "install": install }), None).await {
        (Some(200), body) => {
            let (Some(token), Some(email)) = (body["token"].as_str(), body["email"].as_str()) else {
                return Err(refusal(Some(200), &Value::Null));
            };
            let kept = app
                .state::<Account>()
                .change(&app, |kept| {
                    kept.token = Some(token.into());
                    kept.email = Some(email.into());
                    // Today's beat goes again, now with the person.
                    kept.beat = None;
                })
                .map_err(|e| e.to_string())?;
            tauri::async_runtime::spawn(beat(app.clone()));
            Ok(said(&kept))
        }
        (status, body) => Err(refusal(status, &body)),
    }
}

#[tauri::command]
pub async fn sign_out(app: AppHandle) -> Result<Value, String> {
    let account = app.state::<Account>();
    let token = account.kept(&app).map_err(|e| e.to_string())?.token;
    let kept = account
        .change(&app, |kept| {
            kept.token = None;
            kept.email = None;
        })
        .map_err(|e| e.to_string())?;
    // Signed out here whether or not the server hears it.
    if let Some(token) = token {
        post("/api/sign-out", json!({}), Some(&token)).await;
    }
    Ok(said(&kept))
}

fn today() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%d").to_string()
}

/// Today's beat, unless the server already took one.
async fn beat(app: AppHandle) {
    let account = app.state::<Account>();
    let Ok(kept) = account.kept(&app) else { return };
    let today = today();
    if !kept.beat_due(&today) {
        return;
    }
    let body = json!({ "install": kept.install, "version": app.package_info().version.to_string(), "os": OS });
    if let (Some(204), _) = post("/api/beat", body, kept.token.as_deref()).await {
        account.change(&app, |kept| kept.beat = Some(today)).ok();
    }
}

/// While the app runs: a beat soon after it opens and each day it stays open, sent once the internet is there.
pub async fn beats(app: AppHandle) {
    tokio::time::sleep(FIRST_BEAT).await;
    loop {
        beat(app.clone()).await;
        tokio::time::sleep(LOOK).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_ids_are_22_url_safe_characters() {
        let id = new_install().unwrap();
        assert!(is_install(&id), "{id}");
        assert_ne!(id, new_install().unwrap());
        assert!(!is_install("short"));
        assert!(!is_install("abcdefghijklmnopqrstu!"));
    }

    #[test]
    fn emails_are_trimmed_lowercased_and_checked() {
        assert_eq!(clean_email("  Ada@Example.COM ").as_deref(), Some("ada@example.com"));
        for bad in ["", "ada", "ada@example", "@example.com", "ada@.com", "a b@c.de", "ada@b@c.de", "ada@example."] {
            assert_eq!(clean_email(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_refusal_gives_the_servers_words_or_says_what_went_wrong() {
        assert_eq!(refusal(Some(400), &json!({ "error": "That code isn't right." })), "That code isn't right.");
        assert_eq!(refusal(Some(500), &Value::Null), "Something went wrong on our side. Try again in a minute.");
        assert_eq!(refusal(None, &Value::Null), OFFLINE);
    }

    #[test]
    fn signed_in_needs_both_the_email_and_the_token() {
        let mut kept = Kept::fresh("abcdefghijklmnopqrstuv".into());
        assert!(!kept.signed_in());
        kept.email = Some("ada@example.com".into());
        assert!(!kept.signed_in());
        kept.token = Some("t".into());
        assert!(kept.signed_in());
        assert_eq!(said(&kept), json!({ "email": "ada@example.com" }));
    }

    #[test]
    fn one_beat_a_day() {
        let mut kept = Kept::fresh("abcdefghijklmnopqrstuv".into());
        assert!(kept.beat_due("2027-01-01"));
        kept.beat = Some("2027-01-01".into());
        assert!(!kept.beat_due("2027-01-01"));
        assert!(kept.beat_due("2027-01-02"));
    }

    #[test]
    fn what_is_kept_reads_back_and_a_bad_file_starts_over() {
        let folder = std::env::temp_dir().join(format!("ukoo-account-{}", std::process::id()));
        let file = folder.join(KEPT);
        let kept = Kept { email: Some("ada@example.com".into()), token: Some("t".into()), ..Kept::fresh(new_install().unwrap()) };
        write(&file, &kept).unwrap();
        assert_eq!(read(&file), Some(kept));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        fs::write(&file, br#"{"install":"bad"}"#).unwrap();
        assert_eq!(read(&file), None);
        fs::remove_dir_all(folder).ok();
    }
}
