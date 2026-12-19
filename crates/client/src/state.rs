//! Servers, running jobs and changes that wait for confirmation. Passwords live only here, in
//! memory; the file on disk keeps addresses and names.
use crate::keychain;
use crate::{
    actions::{self, Output, Step},
    report,
    ssh::{self, Auth, HostKey, Secret, Target},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PARALLEL: usize = 8;
const KEPT_JOBS: usize = 200;
const LOG_LIMIT: usize = 200 * 1024;
/// What `ht updates apply --expect-stdin` says when the list is no longer the previewed one.
const STALE: &str = "changed since the preview";
/// How `ht ... --progress` marks the lines that say how far apt is.
const PROGRESS: &str = "@progress ";
const STEP: &str = "@step ";
const PARTIAL: &str = "@partial ";
/// What `ht` and the upload script report on the error output.
const STEPS: [&str; 5] = ["run", "system", "updates", "security", "services"];

/// A panic in one job must not stop the whole program.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Where the saved servers and settings are. A folder that still has the former name of the
/// program is moved here once, with everything in it.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TWC_CONFIG_DIR") {
        return dir.into();
    }
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let (new, old) = if cfg!(target_os = "macos") {
            let base = ssh::home().join("Library/Application Support");
            (base.join("HostTuner"), base.join("Tunewright"))
        } else if let Some(dir) = std::env::var_os("APPDATA") {
            let base = PathBuf::from(dir);
            (base.join("HostTuner"), base.join("Tunewright"))
        } else {
            let base = ssh::home().join(".config");
            (base.join("hosttuner"), base.join("tunewright"))
        };
        if !new.exists() && old.is_dir() {
            let _ = std::fs::rename(&old, &new);
        }
        // Where the move was not possible, the old folder is still the one in use.
        if !new.exists() && old.is_dir() {
            old
        } else {
            new
        }
    })
    .clone()
}

/// What is written to disk about a server. There is no field for a password.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Saved {
    pub name: String,
    pub host: String,
    pub port: Option<u16>,
    pub user: String,
    /// `password`, `key` or `agent`.
    pub auth: String,
    pub key_path: String,
    pub group: String,
    /// A server to go through first: `[user@]host[:port]`. Reached by key or agent only.
    #[serde(default)]
    pub jump: String,
    /// Keep the passwords of this server in the system's password store.
    pub remember: bool,
}

/// Where a server is and how to log in there.
#[derive(Clone, Default, PartialEq)]
pub struct Endpoint {
    host: String,
    port: Option<u16>,
    user: String,
    auth: String,
    key_path: String,
}

impl Saved {
    fn endpoint(&self) -> Endpoint {
        Endpoint {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            auth: self.auth.clone(),
            key_path: self.key_path.clone(),
        }
    }
}

#[derive(Serialize, Clone)]
pub struct Probe {
    pub uid: u32,
    pub arch: String,
    pub hostname: String,
    pub os: String,
    /// `root`, `nopasswd` or `password`.
    pub sudo: &'static str,
}

#[derive(Serialize, Clone)]
pub struct Server {
    pub id: u64,
    #[serde(flatten)]
    pub saved: Saved,
    #[serde(skip)]
    pub password: Secret,
    #[serde(skip)]
    pub passphrase: Secret,
    #[serde(skip)]
    pub sudo_password: Secret,
    /// Whether a password is held, so the page can ask for a missing one.
    pub has_password: bool,
    pub probe: Option<Probe>,
    /// `new`, `ok`, `error` or `hostkey`.
    pub state: &'static str,
    pub message: String,
    /// Large; the page asks for it separately.
    #[serde(skip)]
    pub overview: Option<Value>,
    pub checked: u64,
}

impl Server {
    fn new(id: u64, saved: Saved) -> Self {
        Self {
            id,
            saved,
            password: Secret::default(),
            passphrase: Secret::default(),
            sudo_password: Secret::default(),
            has_password: false,
            probe: None,
            state: "new",
            message: String::new(),
            overview: None,
            checked: 0,
        }
    }

    pub fn target(&self) -> Result<Target, String> {
        let auth = match self.saved.auth.as_str() {
            "password" => {
                if self.password.is_empty() {
                    return Err("Enter the password for this server (it is not saved)".into());
                }
                Auth::Password(self.password.clone())
            }
            "key" => {
                check_key(&self.saved.key_path)?;
                Auth::Key {
                    path: self.saved.key_path.clone(),
                    passphrase: self.passphrase.clone(),
                }
            }
            _ => Auth::Agent,
        };
        Ok(Target {
            host: self.saved.host.clone(),
            port: self.saved.port,
            user: self.saved.user.clone(),
            auth,
            jump: self.saved.jump.clone(),
        })
    }
}

/// A private key that can be used. The words before the colon are translated by the page.
fn check_key(path: &str) -> Result<(), String> {
    use std::io::Read;
    const PUBLIC: &str = "key-public: Give the private key, without .pub";
    if path.to_ascii_lowercase().ends_with(".pub") {
        return Err(PUBLIC.into());
    }
    let file = ssh::expand_home(path);
    if !file.is_file() {
        return Err(format!("key-missing: There is no key file {path}"));
    }
    let mut start = [0u8; 11];
    let read = std::fs::File::open(&file)
        .and_then(|mut f| f.read(&mut start))
        .map_err(|e| format!("key-unreadable: Cannot read {path}: {e}"))?;
    // A public key is one line that starts with its type.
    if [b"ssh-".as_slice(), b"ecdsa-", b"sk-"]
        .iter()
        .any(|p| start[..read].starts_with(p))
    {
        return Err(PUBLIC.into());
    }
    Ok(())
}

fn validate(saved: &Saved) -> Result<(), String> {
    if !ssh::valid_host(&saved.host) {
        return Err("The address may contain letters, digits, dots, colons and dashes".into());
    }
    if !ssh::valid_user(&saved.user) {
        return Err("Invalid user name".into());
    }
    if saved.port == Some(0) {
        return Err("Invalid port".into());
    }
    if !saved.jump.is_empty() && !ssh::valid_jump(&saved.jump) {
        return Err("The jump server is written user@host or host:port".into());
    }
    if !matches!(saved.auth.as_str(), "password" | "key" | "agent") {
        return Err("Choose how to log in".into());
    }
    if saved.auth == "key"
        && (saved.key_path.is_empty()
            || saved.key_path.starts_with('-')
            || saved.key_path.chars().any(char::is_control))
    {
        return Err("Give the path of the private key".into());
    }
    if [&saved.name, &saved.group]
        .iter()
        .any(|s| s.len() > 100 || s.chars().any(char::is_control))
    {
        return Err("The name or group is too long".into());
    }
    Ok(())
}

fn category_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 100 || name.chars().any(char::is_control) {
        return Err("The name or group is too long".into());
    }
    Ok(name.to_owned())
}

#[derive(Serialize, Clone)]
pub struct Job {
    pub id: u64,
    pub server: u64,
    pub action: String,
    pub params: Value,
    /// The server entry as it was when the person asked. A job never follows a later edit.
    #[serde(skip)]
    pub endpoint: Endpoint,
    /// `queued`, `running`, `done` or `failed`.
    pub state: &'static str,
    pub log: String,
    /// `{share, text}` from apt while it installs.
    pub progress: Value,
    /// What it is doing now, one of `STEPS`.
    pub step: &'static str,
    /// Parts of the result that arrived before the end.
    pub partial: Value,
    /// When it left the queue.
    pub began: u64,
    pub result: Value,
    pub error: String,
    pub kind: &'static str,
    pub fingerprints: Vec<String>,
    pub started: u64,
    pub finished: u64,
}

/// A change that a timer undoes unless it is confirmed from a new session.
#[derive(Serialize, Clone)]
pub struct Pending {
    pub server: u64,
    pub id: String,
    /// `fix` or `net`.
    pub kind: &'static str,
    pub what: String,
    pub deadline: u64,
}

#[derive(Default)]
struct Inner {
    servers: Vec<Server>,
    jobs: Vec<Job>,
    pending: Vec<Pending>,
    host_keys: HashMap<u64, HostKey>,
    locks: HashMap<u64, Arc<RwLock<()>>>,
    next: u64,
}

pub struct App {
    inner: Mutex<Inner>,
    slots: (Mutex<usize>, Condvar),
    config_dir: PathBuf,
    /// From the command line only.
    bin_dir: Option<PathBuf>,
    /// The last look for the server programs, and when.
    found: Mutex<Option<(std::time::Instant, Vec<Value>)>>,
}

struct Failure {
    kind: &'static str,
    message: String,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            kind: "error",
            message,
        }
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

/// The name a password has in the password store: tied to the address it was typed for.
fn secret_name(saved: &Saved, kind: &str) -> String {
    let port = saved.port.unwrap_or(22);
    format!("{kind}:{}@{}:{port}", saved.user, saved.host)
}

fn forget_secrets(saved: &Saved) {
    for kind in ["login", "passphrase", "sudo"] {
        keychain::delete(&secret_name(saved, kind));
    }
}

impl App {
    pub fn new(config_dir: PathBuf, bin_dir: Option<PathBuf>) -> Self {
        let mut inner = Inner::default();
        let saved: Vec<Saved> = std::fs::read(config_dir.join("servers.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for entry in saved.into_iter().filter(|s| validate(s).is_ok()) {
            inner.next += 1;
            let mut server = Server::new(inner.next, entry);
            if server.saved.remember {
                for (kind, slot) in [
                    ("login", &mut server.password),
                    ("passphrase", &mut server.passphrase),
                    ("sudo", &mut server.sudo_password),
                ] {
                    if let Some(kept) = keychain::load(&secret_name(&server.saved, kind))
                        && let Ok(secret) = Secret::new(&kept)
                    {
                        *slot = secret;
                    }
                }
                server.has_password = !server.password.is_empty();
            }
            inner.servers.push(server);
        }
        Self {
            inner: Mutex::new(inner),
            slots: (Mutex::new(0), Condvar::new()),
            config_dir,
            bin_dir,
            found: Mutex::new(None),
        }
    }

    fn save(&self, servers: &[Server]) -> Result<(), String> {
        let saved: Vec<&Saved> = servers.iter().map(|s| &s.saved).collect();
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&self.config_dir)?;
            ssh::private(&self.config_dir, 0o700)?;
            let path = self.config_dir.join("servers.json");
            std::fs::write(&path, serde_json::to_vec_pretty(&saved)?)?;
            ssh::private(&path, 0o600)
        };
        write().map_err(|e| format!("could not save the server list: {e}"))
    }

    pub fn busy(&self) -> bool {
        locked(&self.inner)
            .jobs
            .iter()
            .any(|j| matches!(j.state, "queued" | "running"))
    }

    /// Adds a server, or changes one when `id` is given. An empty password keeps the old one.
    pub fn put_server(&self, body: &Value) -> Result<u64, String> {
        let text = |key: &str| body[key].as_str().unwrap_or_default().trim().to_owned();
        let port = match &body["port"] {
            Value::Null => None,
            v if v.as_str() == Some("") => None,
            v => Some(
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                    .and_then(|n| u16::try_from(n).ok())
                    .ok_or("Invalid port")?,
            ),
        };
        let mut saved = Saved {
            name: text("name"),
            host: text("host"),
            port,
            user: text("user"),
            auth: text("auth"),
            key_path: text("key_path"),
            group: text("group"),
            jump: text("jump"),
            remember: body["remember"] == true,
        };
        if saved.user.is_empty() {
            saved.user = "root".into();
        }
        if saved.name.is_empty() {
            saved.name = saved.host.clone();
        }
        validate(&saved)?;
        if saved.auth == "key" {
            check_key(&saved.key_path)?;
        }
        let secret = |key: &str| Secret::new(body[key].as_str().unwrap_or_default());
        let (password, passphrase, sudo) = (
            secret("password")?,
            secret("passphrase")?,
            secret("sudo_password")?,
        );
        let mut inner = locked(&self.inner);
        let index = match body["id"].as_u64() {
            Some(id) => inner
                .servers
                .iter()
                .position(|s| s.id == id)
                .ok_or("no such server")?,
            None => {
                inner.next += 1;
                let id = inner.next;
                inner.servers.push(Server::new(id, Saved::default()));
                inner.servers.len() - 1
            }
        };
        let server = &mut inner.servers[index];
        let moved = server.saved.host != saved.host
            || server.saved.port != saved.port
            || server.saved.user != saved.user
            || server.saved.jump != saved.jump;
        if moved {
            // A password typed for one address must never be sent to another.
            server.password = Secret::default();
            server.sudo_password = Secret::default();
            server.overview = None;
        }
        let moved_id = moved.then_some(server.id);
        // What was kept for another address, or is no longer wanted, is taken away.
        if server.saved.remember && (moved || !saved.remember) {
            forget_secrets(&server.saved);
        }
        server.saved = saved;
        for (slot, value) in [
            (&mut server.password, password),
            (&mut server.passphrase, passphrase),
            (&mut server.sudo_password, sudo),
        ] {
            if !value.is_empty() {
                *slot = value;
            }
        }
        server.has_password = !server.password.is_empty();
        if server.saved.remember {
            for (kind, secret) in [
                ("login", &server.password),
                ("passphrase", &server.passphrase),
                ("sudo", &server.sudo_password),
            ] {
                if !secret.is_empty() {
                    keychain::store(&secret_name(&server.saved, kind), secret.expose());
                }
            }
        }
        server.probe = None;
        server.state = "new";
        server.message.clear();
        let id = server.id;
        if let Some(old) = moved_id {
            // Nothing learned from the old address belongs to the new one.
            inner
                .jobs
                .retain(|j| j.server != old || matches!(j.state, "queued" | "running"));
            inner.pending.retain(|p| p.server != old);
            inner.host_keys.remove(&old);
        }
        self.save(&inner.servers)?;
        Ok(id)
    }

    /// Categories of the server list: those made by hand, empty ones too, and those in use.
    pub fn categories(&self) -> Vec<String> {
        let mut all = self.made_categories();
        all.extend(
            locked(&self.inner)
                .servers
                .iter()
                .map(|s| s.saved.group.clone())
                .filter(|g| !g.is_empty()),
        );
        all.sort_by_key(|c| (c.to_lowercase(), c.clone()));
        all.dedup();
        all
    }

    fn made_categories(&self) -> Vec<String> {
        std::fs::read(self.config_dir.join("categories.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save_categories(&self, names: &[String]) -> Result<(), String> {
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&self.config_dir)?;
            ssh::private(&self.config_dir, 0o700)?;
            let path = self.config_dir.join("categories.json");
            std::fs::write(&path, serde_json::to_vec_pretty(names)?)?;
            ssh::private(&path, 0o600)
        };
        write().map_err(|e| format!("could not save the categories: {e}"))
    }

    pub fn add_category(&self, name: &str) -> Result<(), String> {
        let name = category_name(name)?;
        let mut made = self.made_categories();
        if !made.contains(&name) {
            made.push(name);
        }
        self.save_categories(&made)
    }

    /// Renames a category, or removes it when `new` is `None`. Its servers move with it, or are
    /// left without a category; none is removed.
    pub fn change_category(&self, old: &str, new: Option<&str>) -> Result<(), String> {
        let new = new.map(category_name).transpose()?;
        let mut made = self.made_categories();
        made.retain(|c| c != old);
        if let Some(new) = &new
            && !made.contains(new)
        {
            made.push(new.clone());
        }
        self.save_categories(&made)?;
        let mut inner = locked(&self.inner);
        for server in inner.servers.iter_mut().filter(|s| s.saved.group == old) {
            server.saved.group = new.clone().unwrap_or_default();
        }
        self.save(&inner.servers)
    }

    /// Puts servers into a category; an empty name takes them out of theirs.
    pub fn set_category(&self, ids: &[u64], name: &str) -> Result<(), String> {
        let name = if name.is_empty() {
            String::new()
        } else {
            category_name(name)?
        };
        // The category they leave stays, though it may now be empty.
        let mut made = self.made_categories();
        for group in locked(&self.inner)
            .servers
            .iter()
            .filter(|s| ids.contains(&s.id) && !s.saved.group.is_empty())
            .map(|s| s.saved.group.clone())
        {
            if !made.contains(&group) {
                made.push(group);
            }
        }
        self.save_categories(&made)?;
        let mut inner = locked(&self.inner);
        for server in inner.servers.iter_mut().filter(|s| ids.contains(&s.id)) {
            server.saved.group = name.clone();
        }
        self.save(&inner.servers)
    }

    /// The `ssh` command that opens a shell on a server, with its login.
    pub fn shell_command(&self, id: u64) -> Result<std::process::Command, String> {
        let target = locked(&self.inner)
            .servers
            .iter()
            .find(|s| s.id == id)
            .ok_or("no such server")?
            .target()?;
        ssh::shell(&target)
    }

    /// The login of a server, for what runs beside the jobs (tunnels).
    pub fn target_of(&self, id: u64) -> Result<ssh::Target, String> {
        locked(&self.inner)
            .servers
            .iter()
            .find(|s| s.id == id)
            .ok_or("no such server")?
            .target()
    }

    pub fn remove_server(&self, id: u64) -> Result<(), String> {
        let mut inner = locked(&self.inner);
        if let Some(gone) = inner
            .servers
            .iter()
            .find(|s| s.id == id && s.saved.remember)
        {
            forget_secrets(&gone.saved);
        }
        inner.servers.retain(|s| s.id != id);
        inner.pending.retain(|p| p.server != id);
        inner.host_keys.remove(&id);
        self.save(&inner.servers)
    }

    /// Accepts the fingerprint that was shown for this server.
    pub fn trust(&self, server: u64, fingerprints: &[String]) -> Result<(), String> {
        let mut inner = locked(&self.inner);
        let key = inner
            .host_keys
            .get(&server)
            .ok_or("There is no key waiting for this server")?;
        if key.fingerprints != fingerprints {
            return Err("The key changed since it was shown; check again".into());
        }
        ssh::trust(key)?;
        inner.host_keys.remove(&server);
        Ok(())
    }

    /// The state shown by the page. Job results are fetched one at a time.
    /// Where the server programs are. Looked up on disk at most every few seconds: the window
    /// asks for a snapshot many times a second.
    fn binaries(&self) -> Vec<Value> {
        let mut kept = locked(&self.found);
        if let Some((at, list)) = kept.as_ref()
            && at.elapsed() < std::time::Duration::from_secs(5)
        {
            return list.clone();
        }
        let list: Vec<Value> = ["x86_64", "aarch64"]
            .iter()
            .map(|arch| match find_binary(self.bin_dir.as_deref(), arch) {
                Ok(found) => json!({"arch": arch, "path": found.map(|p| p.display().to_string())}),
                Err(error) => json!({"arch": arch, "path": null, "error": error}),
            })
            .collect();
        *kept = Some((std::time::Instant::now(), list.clone()));
        list
    }

    pub fn snapshot(&self) -> Value {
        let mut inner = locked(&self.inner);
        let time = now();
        inner.pending.retain(|p| p.deadline > time);
        let jobs: Vec<Value> = inner
            .jobs
            .iter()
            .map(|j| {
                let tail: Vec<&str> = j.log.lines().rev().take(3).collect();
                json!({
                    "id": j.id, "server": j.server, "action": j.action, "state": j.state,
                    "error": j.error, "kind": j.kind, "fingerprints": j.fingerprints,
                    "progress": j.progress,
                    "step": j.step, "partial": j.partial, "started": j.started, "began": j.began,
                    "tail": tail.into_iter().rev().collect::<Vec<_>>().join("\n"),
                })
            })
            .collect();
        let binaries = self.binaries();
        let servers: Vec<Value> = inner
            .servers
            .iter()
            .map(|s| {
                let mut value = json!(s);
                value["summary"] = s.overview.as_ref().map_or(Value::Null, summarize);
                value
            })
            .collect();
        json!({
            "servers": servers, "jobs": jobs, "pending": inner.pending, "now": time,
            "binaries": binaries, "keys": local_keys(),
        })
    }

    /// Everything the last check of one server found.
    pub fn overview(&self, id: u64) -> Option<Value> {
        locked(&self.inner)
            .servers
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.overview.clone())
    }

    pub fn job(&self, id: u64) -> Option<Job> {
        locked(&self.inner)
            .jobs
            .iter()
            .find(|j| j.id == id)
            .cloned()
    }

    /// Checks the whole request first, so that a refused one starts nothing on any server.
    pub fn start(self: &Arc<Self>, body: &Value) -> Result<Vec<u64>, String> {
        let action = body["action"].as_str().unwrap_or_default().to_owned();
        let params = body["params"].clone();
        let consent: Vec<String> = body["consent"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if action != "connect" {
            actions::build(&action, &params, &consent)?;
        }
        let servers: Vec<u64> = body["servers"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        let mut ids = Vec::new();
        {
            let mut inner = locked(&self.inner);
            if servers.is_empty() {
                return Err("Choose a server".into());
            }
            if servers
                .iter()
                .any(|id| !inner.servers.iter().any(|s| s.id == *id))
            {
                return Err("no such server".into());
            }
            for server in servers {
                // A second click while it waits or runs does not add a second run.
                if let Some(same) = inner.jobs.iter().find(|j| {
                    j.server == server
                        && j.action == action
                        && j.params == params
                        && matches!(j.state, "queued" | "running")
                }) {
                    ids.push((same.id, false));
                    continue;
                }
                let endpoint = inner
                    .servers
                    .iter()
                    .find(|s| s.id == server)
                    .map(|s| s.saved.endpoint())
                    .unwrap_or_default();
                inner.next += 1;
                let id = inner.next;
                inner.jobs.push(Job {
                    id,
                    server,
                    action: action.clone(),
                    params: params.clone(),
                    endpoint,
                    state: "queued",
                    log: String::new(),
                    progress: Value::Null,
                    step: "",
                    partial: Value::Null,
                    began: 0,
                    result: Value::Null,
                    error: String::new(),
                    kind: "",
                    fingerprints: Vec::new(),
                    started: now(),
                    finished: 0,
                });
                ids.push((id, true));
            }
            while inner.jobs.len() > KEPT_JOBS {
                let Some(old) = inner
                    .jobs
                    .iter()
                    .position(|j| matches!(j.state, "done" | "failed"))
                else {
                    break;
                };
                inner.jobs.remove(old);
            }
        }
        for &(job, _) in ids.iter().filter(|(_, new)| *new) {
            let app = Arc::clone(self);
            let consent = consent.clone();
            std::thread::spawn(move || app.work(job, &consent));
        }
        Ok(ids.into_iter().map(|(id, _)| id).collect())
    }

    /// Drops a job that has not started yet. A running one cannot be stopped from here.
    pub fn cancel(&self, id: u64) -> Result<(), String> {
        let mut inner = locked(&self.inner);
        let job = inner
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.state == "queued")
            .ok_or("Only a job that is still waiting can be cancelled")?;
        job.state = "failed";
        job.kind = "cancelled";
        job.error = "Cancelled before it started".into();
        job.finished = now();
        Ok(())
    }

    fn update_job(&self, id: u64, change: impl FnOnce(&mut Job)) {
        if let Some(job) = locked(&self.inner).jobs.iter_mut().find(|j| j.id == id) {
            change(job);
        }
    }

    /// Records what a job found, unless the entry was edited while the job ran.
    fn update_server(&self, job: &Job, change: impl FnOnce(&mut Server)) {
        let mut inner = locked(&self.inner);
        if let Some(server) = inner.servers.iter_mut().find(|s| s.id == job.server)
            && server.saved.endpoint() == job.endpoint
        {
            change(server);
        }
    }

    fn work(&self, job_id: u64, consent: &[String]) {
        let Some(job) = self.job(job_id) else { return };
        let step = if job.action == "connect" {
            None
        } else {
            match actions::build(&job.action, &job.params, consent) {
                Ok(step) => Some(step),
                Err(e) => return self.finish(&job, Err(e.into())),
            }
        };
        let urgent = step.as_ref().is_some_and(|s| s.urgent);
        let lock = Arc::clone(locked(&self.inner).locks.entry(job.server).or_default());
        // Reading runs side by side; a change has the server to itself. A confirmation waits
        // for neither: its timer is running.
        let changes = step
            .as_ref()
            .is_some_and(|s| !s.words.is_empty() || s.expect.is_some());
        let _reading =
            (!urgent && !changes).then(|| lock.read().unwrap_or_else(|e| e.into_inner()));
        let _changing =
            (!urgent && changes).then(|| lock.write().unwrap_or_else(|e| e.into_inner()));
        let _slot = (!urgent).then(|| Slot::take(&self.slots));
        // It may have been cancelled while it waited.
        let mut start = false;
        self.update_job(job_id, |j| {
            start = j.state == "queued";
            if start {
                j.state = "running";
                j.began = now();
            }
        });
        if !start {
            return;
        }
        let result = self.execute(&job, step);
        self.finish(&job, result);
    }

    fn finish(&self, job: &Job, result: Result<Value, Failure>) {
        let time = now();
        match result {
            Ok(value) => {
                self.after_success(job, &value);
                self.update_job(job.id, |j| {
                    j.state = "done";
                    j.result = value;
                    j.finished = time;
                });
            }
            Err(failure) => {
                let mut fingerprints = Vec::new();
                let mut message = failure.message;
                if failure.kind == "hostkey" {
                    let target = locked(&self.inner)
                        .servers
                        .iter()
                        .find(|s| s.id == job.server && s.saved.endpoint() == job.endpoint)
                        .and_then(|s| s.target().ok());
                    match target.map(|t| ssh::scan_host_key(&t)) {
                        Some(Ok(key)) => {
                            fingerprints = key.fingerprints.clone();
                            message = "This server is new. Compare its fingerprint.".into();
                            locked(&self.inner).host_keys.insert(job.server, key);
                        }
                        Some(Err(e)) => message = e,
                        None => {}
                    }
                }
                let state = match failure.kind {
                    "hostkey" => "hostkey",
                    "hostkey-changed" | "auth" => "error",
                    kind if ssh::is_unreachable(kind) => "error",
                    // The server answered; the command itself failed.
                    _ => "",
                };
                if !state.is_empty() {
                    let message = message.clone();
                    self.update_server(job, |s| {
                        s.state = state;
                        s.message = message;
                        s.probe = None;
                    });
                }
                self.update_job(job.id, |j| {
                    j.state = "failed";
                    j.error = message;
                    j.kind = failure.kind;
                    j.fingerprints = fingerprints;
                    j.finished = time;
                });
            }
        }
    }

    fn after_success(&self, job: &Job, value: &Value) {
        let id = value["id"].as_str().unwrap_or_default().to_owned();
        match job.action.as_str() {
            "overview" => {
                let mut value = value.clone();
                let before = locked(&self.inner)
                    .servers
                    .iter()
                    .find(|s| s.id == job.server)
                    .and_then(|s| s.overview.clone());
                let alerts = crate::watch::alerts(before.as_ref(), &value);
                value["alerts"] = serde_json::json!(alerts);
                crate::watch::record(
                    &self.config_dir,
                    job.server,
                    &crate::watch::snapshot(&value, now()),
                );
                self.update_server(job, |s| {
                    // So the window can say how the score moved since the last check.
                    if let Some(before) = s.overview.as_ref().and_then(|o| o["score"].as_i64()) {
                        value["score_prev"] = before.into();
                    }
                    s.overview = Some(value);
                    s.checked = now();
                });
            }
            "apply" | "fix-apply" if value["needs_confirm"] == true && !id.is_empty() => {
                let kind = if job.action == "apply" { "net" } else { "fix" };
                let what = job.params[if kind == "net" { "profile" } else { "fix" }]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                // A little less than the server's window, to be on the safe side.
                let window = value["confirm_seconds"].as_u64().unwrap_or(120);
                locked(&self.inner).pending.push(Pending {
                    server: job.server,
                    id,
                    kind,
                    what,
                    deadline: now() + window.saturating_sub(10),
                });
            }
            "fix-confirm" | "net-confirm" | "fix-rollback" | "rollback" => {
                let id = job.params["id"].as_str().unwrap_or_default().to_owned();
                locked(&self.inner)
                    .pending
                    .retain(|p| !(p.server == job.server && p.id == id));
            }
            _ => {}
        }
    }

    fn execute(&self, job: &Job, step: Option<Step>) -> Result<Value, Failure> {
        let server = locked(&self.inner)
            .servers
            .iter()
            .find(|s| s.id == job.server)
            .cloned()
            .ok_or("no such server")?;
        if server.saved.endpoint() != job.endpoint {
            return Err(Failure {
                kind: "edited",
                message:
                    "The server settings were changed after this was requested; nothing was run"
                        .into(),
            });
        }
        let target = server.target()?;
        let sudo_password = if server.sudo_password.is_empty() {
            server.password.clone()
        } else {
            server.sudo_password.clone()
        };
        let probe = match (&server.probe, &step) {
            // The password was proven when the server was probed. A task first runs the copy
            // on the server, with next to nothing for a changed password to eat; any failure
            // drops the probe, so it is proven again.
            (Some(probe), Some(_)) => probe.clone(),
            _ => {
                self.update_job(job.id, |j| j.step = "connect");
                let probe = probe_server(&target, &sudo_password)?;
                let copy = probe.clone();
                self.update_server(job, |s| {
                    s.probe = Some(copy);
                    s.state = "ok";
                    s.message.clear();
                });
                probe
            }
        };
        let Some(step) = step else {
            return Ok(json!(probe));
        };
        let path = find_binary(self.bin_dir.as_deref(), &probe.arch)?.ok_or_else(|| {
            format!(
                "There is no Linux binary of ht for {}. Build it with cargo xtask release and start htc with --bin-dir dist.",
                probe.arch
            )
        })?;
        let binary = read_binary(&path)?;
        let marker = format!("TWC-BEGIN-{}", crate::random_hex(8));
        let name = ssh::stored_name(&binary);
        // The command and what goes to it: without the binary first, with it if the server
        // has no copy of this build.
        let request = |send: bool| {
            let script = if send {
                ssh::payload_script(&marker, binary.len(), &name, &step.args)
            } else {
                ssh::stored_script(&marker, &name, binary.len(), &step.args)
            };
            let quoted = ssh::quote(&script);
            let mut input = Vec::new();
            let remote = match probe.sudo {
                "root" => format!("sh -c {quoted}"),
                "nopasswd" => format!("sudo -n sh -c {quoted}"),
                _ => {
                    input.extend_from_slice(sudo_password.expose().as_bytes());
                    input.push(b'\n');
                    format!("sudo -S -p '' -k sh -c {quoted}")
                }
            };
            input.extend_from_slice(marker.as_bytes());
            input.push(b'\n');
            if send {
                input.extend_from_slice(&binary);
            }
            let words = step.words.iter().copied();
            for line in step.expect.as_deref().into_iter().chain(words) {
                input.extend_from_slice(line.as_bytes());
                input.push(b'\n');
            }
            (remote, input)
        };
        let text_output = step.output == Output::Text;
        // Unfinished lines of the two outputs: they carry steps and progress.
        let mut unfinished = [Vec::new(), Vec::new()];
        let mut send = false;
        let mut out = loop {
            let (remote, input) = request(send);
            if send {
                self.update_job(job.id, |j| j.step = "upload");
            }
            let out = ssh::run(
                &target,
                &remote,
                input,
                step.timeout,
                // A confirmation proves a NEW login works, so it must not ride on an old one.
                job.action != "fix-confirm",
                &mut |is_error, data| {
                    if is_error || text_output {
                        let lines = &mut unfinished[usize::from(is_error)];
                        lines.extend_from_slice(data);
                        let marks = if is_error {
                            Marks::Steps
                        } else if step.progress {
                            Marks::Progress
                        } else {
                            Marks::None
                        };
                        let taken = take_lines(lines, marks);
                        self.update_job(job.id, |j| taken.record(j));
                    }
                },
            )?;
            if !send && out.code == Some(ssh::NOT_STORED) {
                send = true;
                continue;
            }
            break out;
        };
        if out.code != Some(0) {
            self.update_server(job, |s| s.probe = None);
        }
        // The last line may lack its end.
        for mut lines in unfinished {
            if !lines.is_empty() {
                lines.push(b'\n');
                let taken = take_lines(&mut lines, Marks::None);
                self.update_job(job.id, |j| taken.record(j));
            }
        }
        // The markers are not part of any message.
        out.stderr = out
            .stderr
            .split_inclusive('\n')
            .filter(|line| !line.starts_with(STEP) && !line.starts_with(PARTIAL))
            .collect();
        let mut stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if step.progress {
            stdout = stdout
                .split_inclusive('\n')
                .filter(|line| !line.starts_with(PROGRESS))
                .collect();
        }
        match out.code {
            Some(0) => {}
            Some(255) => {
                return Err(Failure {
                    kind: ssh::failure_kind(&out.stderr),
                    message: last_lines(&out.stderr),
                });
            }
            _ if out.stderr.contains(STALE) => {
                return Err(Failure {
                    kind: "stale-plan",
                    message: last_lines(&out.stderr),
                });
            }
            _ => return Err(explain(&out.stderr).into()),
        }
        Ok(match step.output {
            Output::Json => serde_json::from_str(&stdout)
                .map_err(|e| format!("the server's answer could not be read: {e}"))?,
            Output::Text => json!({"text": stdout}),
            Output::Report => json!({"html": report::to_html(&stdout), "markdown": stdout}),
        })
    }
}

/// The few numbers shown next to a server's name.
fn summarize(overview: &Value) -> Value {
    let count = |key: &str, field: &str, wanted: Value| {
        overview[key]
            .as_array()
            .map(|a| a.iter().filter(|v| v[field] == wanted).count())
    };
    json!({
        "problems": count("audit", "severity", json!("problem")),
        "warnings": count("audit", "severity", json!("warn")),
        "updates": overview["updates"].as_array().map(Vec::len),
        "security": count("updates", "security", json!(true)),
        "reboot": overview["reboot_required"],
        "score": overview["score"],
        "services": overview["services"].as_array().map(Vec::len),
    })
}

/// Which marker lines an output may carry.
#[derive(Clone, Copy, PartialEq)]
enum Marks {
    /// `@step` and `@partial`, on the error output.
    Steps,
    /// `@progress`, on the output of an installation.
    Progress,
    None,
}

/// What the finished lines of an output said.
#[derive(Default)]
struct Lines {
    text: String,
    progress: Option<Value>,
    step: Option<&'static str>,
    partial: serde_json::Map<String, Value>,
}

impl Lines {
    fn record(self, job: &mut Job) {
        append(&mut job.log, &self.text);
        if let Some(progress) = self.progress {
            job.progress = progress;
        }
        if let Some(step) = self.step {
            job.step = step;
        }
        if !self.partial.is_empty() {
            if !job.partial.is_object() {
                job.partial = json!({});
            }
            if let Some(into) = job.partial.as_object_mut() {
                into.extend(self.partial);
            }
        }
    }
}

/// Takes the finished lines out of `unfinished`.
fn take_lines(unfinished: &mut Vec<u8>, marks: Marks) -> Lines {
    let end = unfinished
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    let done: Vec<u8> = unfinished.drain(..end).collect();
    let mut out = Lines::default();
    for line in String::from_utf8_lossy(&done).split_inclusive('\n') {
        let body = line.trim_end();
        if marks == Marks::Progress
            && let Some(rest) = body.strip_prefix(PROGRESS)
        {
            let (share, what) = rest.split_once(' ').unwrap_or((rest, ""));
            if let Ok(share) = share.parse::<f64>()
                && (0.0..=1.0).contains(&share)
            {
                out.progress = Some(json!({"share": share, "text": what}));
            }
        } else if marks == Marks::Steps
            && let Some(name) = body.strip_prefix(STEP)
        {
            // Only known names reach the page.
            out.step = STEPS.into_iter().find(|s| *s == name).or(out.step);
        } else if marks == Marks::Steps
            && let Some(json) = body.strip_prefix(PARTIAL)
        {
            if let Ok(Value::Object(part)) = serde_json::from_str(json) {
                out.partial.extend(part);
            }
        } else {
            out.text.push_str(line);
        }
    }
    out
}

fn append(log: &mut String, data: &str) {
    log.push_str(data);
    if log.len() > LOG_LIMIT {
        let mut cut = log.len() - LOG_LIMIT / 2;
        while !log.is_char_boundary(cut) {
            cut += 1;
        }
        log.drain(..cut);
    }
}

fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(6)..].join("\n")
}

fn explain(stderr: &str) -> String {
    let text = last_lines(stderr);
    if text.contains("unrecognized subcommand") || text.contains("unexpected argument") {
        return format!(
            "The ht binary is older than this client. Build it again with cargo xtask release.\n{text}"
        );
    }
    if text.is_empty() {
        "ht failed without a message".into()
    } else {
        text
    }
}

struct Slot<'a>(&'a (Mutex<usize>, Condvar));

impl<'a> Slot<'a> {
    fn take(slots: &'a (Mutex<usize>, Condvar)) -> Self {
        let mut used = locked(&slots.0);
        while *used >= PARALLEL {
            used = slots.1.wait(used).unwrap_or_else(|e| e.into_inner());
        }
        *used += 1;
        Self(slots)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *locked(&self.0.0) -= 1;
        self.0.1.notify_one();
    }
}

const PROBE: &str = r#"echo "TWC uid $(id -u)"
echo "TWC system $(uname -s)"
echo "TWC arch $(uname -m)"
echo "TWC host $(uname -n)"
echo "TWC os $(. /etc/os-release 2>/dev/null; echo "$PRETTY_NAME")"
if [ "$(id -u)" != 0 ]; then
  if ! command -v sudo >/dev/null 2>&1; then echo "TWC sudo missing"
  elif [ -z "$given" ] && sudo -n -k true 2>/dev/null; then echo "TWC sudo nopasswd"
  else echo "TWC sudo password"
  fi
fi"#;

pub fn parse_probe(text: &str) -> Result<Probe, String> {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| {
                l.strip_prefix("TWC ")?
                    .strip_prefix(name)?
                    .strip_prefix(' ')
            })
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    if field("system") != "Linux" {
        return Err("The server does not run Linux".into());
    }
    let uid: u32 = field("uid")
        .parse()
        .map_err(|_| "could not read the user ID")?;
    let arch = field("arch");
    if !matches!(arch.as_str(), "x86_64" | "aarch64") {
        return Err(format!("Unsupported processor: {arch}"));
    }
    let sudo = if uid == 0 {
        "root"
    } else {
        match field("sudo").as_str() {
            "nopasswd" => "nopasswd",
            "password" => "password",
            _ => return Err("The user is not root and the server has no sudo".into()),
        }
    };
    Ok(Probe {
        uid,
        arch,
        hostname: field("host"),
        os: field("os"),
        sudo,
    })
}

/// The first connection: what the server is and how to become root there.
fn probe_server(target: &Target, sudo_password: &Secret) -> Result<Probe, Failure> {
    let run = |remote: &str, input: Vec<u8>| {
        ssh::run(
            target,
            remote,
            input,
            Duration::from_secs(60),
            true,
            &mut |_, _| {},
        )
    };
    // With a password at hand there is no need to try sudo without one: the server writes
    // every such try into its journal as a refusal.
    let given = if sudo_password.is_empty() { "" } else { "1" };
    let script = format!("given={given}\n{PROBE}");
    let out = run(&format!("sh -c {}", ssh::quote(&script)), Vec::new())?;
    if out.code != Some(0) {
        return Err(Failure {
            kind: ssh::failure_kind(&out.stderr),
            message: last_lines(&out.stderr),
        });
    }
    let probe = parse_probe(&String::from_utf8_lossy(&out.stdout))?;
    if probe.sudo == "password" {
        if sudo_password.is_empty() {
            return Err(Failure {
                kind: "sudo",
                message: "sudo asks for a password: enter it in the server settings".into(),
            });
        }
        // Checked alone, so that a wrong password cannot make sudo read what follows.
        let out = run(
            "sudo -S -p '' -k true",
            format!("{}\n", sudo_password.expose()).into_bytes(),
        )?;
        if out.code != Some(0) {
            return Err(Failure {
                kind: "sudo",
                message: format!("sudo refused: {}", last_lines(&out.stderr)),
            });
        }
    }
    Ok(probe)
}

/// A static Linux binary for `arch`: the right ELF machine and a name that says so.
fn is_linux_binary(path: &Path, arch: &str) -> bool {
    use std::io::Read;
    let mut header = [0u8; 20];
    let machine: u16 = if arch == "x86_64" { 62 } else { 183 };
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && header.starts_with(b"\x7fELF")
        && u16::from_le_bytes([header[18], header[19]]) == machine
}

/// Where to look without `--bin-dir`: next to the program, never in the current directory,
/// which may be anyone's.
fn default_dirs(program_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        program_dir.to_owned(),
        // Inside HostTuner.app the binaries are in Contents/Resources.
        program_dir.join("../Resources"),
    ];
    // `target/debug/htc` in a source tree.
    if cfg!(debug_assertions) {
        dirs.push(program_dir.join("../../dist"));
    }
    dirs
}

/// These programs run as root on every server, so nobody else on this computer may be able to
/// change them: the owner is this user or root, and group and others cannot write.
#[cfg(unix)]
fn check_owner(path: &Path, meta: &std::fs::Metadata) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    unsafe extern "C" {
        /// Always succeeds and touches no memory.
        safe fn getuid() -> u32;
    }
    if meta.uid() != 0 && meta.uid() != getuid() {
        return Err(format!(
            "{} belongs to another user, so it is not used",
            path.display()
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!(
            "{0} can be written by other users, so it is not used. Run: chmod go-w \"{0}\"",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_owner(_: &Path, _: &std::fs::Metadata) -> Result<(), String> {
    Ok(())
}

/// The real file behind `path`, once it and its directory have passed `check_owner`.
fn trusted(path: &Path) -> Result<PathBuf, String> {
    let real = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    for item in [path.parent(), real.parent(), Some(real.as_path())]
        .into_iter()
        .flatten()
    {
        // A bare file name has an empty parent: the current directory.
        let item = if item.as_os_str().is_empty() {
            Path::new(".")
        } else {
            item
        };
        let meta = std::fs::metadata(item).map_err(|e| format!("{}: {e}", item.display()))?;
        check_owner(item, &meta)?;
    }
    Ok(real)
}

/// Reads a binary that `find_binary` returned, checking the very file that is opened.
fn read_binary(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::File::open(path).map_err(failed)?;
    check_owner(path, &file.metadata().map_err(failed)?)?;
    let mut binary = Vec::new();
    file.read_to_end(&mut binary).map_err(failed)?;
    Ok(binary)
}

/// The newest usable `ht` for `arch`. An error says why the one that is there is not used.
pub fn find_binary(chosen: Option<&Path>, arch: &str) -> Result<Option<PathBuf>, String> {
    let dirs = match chosen {
        Some(path) if path.is_file() => {
            return if is_linux_binary(path, arch) {
                trusted(path).map(Some)
            } else {
                Ok(None)
            };
        }
        Some(path) => vec![path.to_owned()],
        None => std::env::current_exe()
            .ok()
            .and_then(|own| own.parent().map(default_dirs))
            .unwrap_or_default(),
    };
    let mut refused = None;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    // `tw-...` is how the files were called up to 0.2.5.
                    .is_some_and(|n| {
                        (n.contains("-linux-TUI-") || n.starts_with("tw-")) && n.contains(arch)
                    })
                    && is_linux_binary(p, arch)
            })
            .collect();
        // With several versions in one directory the highest wins.
        found.sort_by_cached_key(|p| version_key(&p.to_string_lossy()));
        if let Some(newest) = found.pop() {
            match trusted(&newest) {
                Ok(real) => return Ok(Some(real)),
                Err(e) => refused = refused.or(Some(e)),
            }
        }
    }
    refused.map_or(Ok(None), Err)
}

/// The numbers in a file name, so that 0.10.0 is newer than 0.9.0.
fn version_key(name: &str) -> Vec<u64> {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// Private keys in `~/.ssh`, offered as suggestions.
fn local_keys() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(ssh::home().join(".ssh")) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let private = name.strip_suffix(".pub")?;
            e.path()
                .with_file_name(private)
                .is_file()
                .then(|| format!("~/.ssh/{private}"))
        })
        .collect();
    keys.sort();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("twc-test-{}", crate::random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn categories_group_servers_and_never_remove_them() {
        let dir = temp();
        let app = App::new(dir.clone(), None);
        let id = app
            .put_server(&json!({"host":"web1","auth":"agent"}))
            .unwrap();
        app.add_category(" Sites ").unwrap();
        app.add_category("Empty").unwrap();
        app.set_category(&[id], "Sites").unwrap();
        assert_eq!(app.categories(), ["Empty", "Sites"]);
        app.change_category("Sites", Some("Web")).unwrap();
        assert_eq!(app.categories(), ["Empty", "Web"]);
        let again = App::new(dir, None);
        assert_eq!(locked(&again.inner).servers[0].saved.group, "Web");
        again.change_category("Web", None).unwrap();
        assert_eq!(again.categories(), ["Empty"]);
        assert_eq!(locked(&again.inner).servers.len(), 1);
        assert!(again.add_category("  ").is_err());
    }

    #[test]
    fn passwords_are_never_written_or_shown() {
        let dir = temp();
        let app = App::new(dir.clone(), None);
        let id = app
            .put_server(
                &json!({"host":"web1","auth":"password","password":"S3cret!pw",
                "sudo_password":"Other-pw9","port":"2222"}),
            )
            .unwrap();
        let saved = std::fs::read_to_string(dir.join("servers.json")).unwrap();
        let shown = app.snapshot().to_string();
        for text in [&saved, &shown] {
            assert!(!text.contains("S3cret") && !text.contains("Other-pw"));
        }
        assert!(saved.contains("web1") && saved.contains("2222"));
        // A new address must not receive the old password.
        app.put_server(&json!({"id":id,"host":"web2","auth":"password"}))
            .unwrap();
        assert!(locked(&app.inner).servers[0].password.is_empty());
        assert_eq!(
            App::new(dir.clone(), None).snapshot()["servers"][0]["host"],
            "web2"
        );
        assert!(
            app.put_server(&json!({"host":"-oX=y","auth":"agent"}))
                .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_job_does_not_follow_an_edited_server() {
        let dir = temp();
        let app = Arc::new(App::new(dir.clone(), None));
        let first = json!({"host":"web1.invalid","auth":"agent"});
        let id = app.put_server(&first).unwrap();
        for (field, value) in [
            ("host", "web2.invalid"),
            ("port", "2222"),
            ("user", "admin"),
            ("auth", "password"),
        ] {
            let mut entry = first.clone();
            entry["id"] = json!(id);
            app.put_server(&entry).unwrap();
            // Holding the server's lock keeps the job waiting while the entry is edited.
            let lock = Arc::clone(locked(&app.inner).locks.entry(id).or_default());
            let held = lock.write().unwrap_or_else(|e| e.into_inner());
            let job = app
                .start(&json!({"action":"connect","servers":[id]}))
                .unwrap()[0];
            entry[field] = json!(value);
            app.put_server(&entry).unwrap();
            drop(held);
            let started = std::time::Instant::now();
            while app.busy() {
                assert!(started.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(10));
            }
            // A change of address also drops finished jobs, but not one still waiting.
            let job = app.job(job).unwrap();
            assert_eq!((job.state, job.kind), ("failed", "edited"), "{field}");
            assert_eq!(app.snapshot()["servers"][0]["state"], "new", "{field}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn only_binaries_that_others_cannot_change_are_used() {
        use std::os::unix::fs::PermissionsExt;
        let chmod = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let dir = temp();
        let binary = dir.join("tw-1.0.0-x86_64-linux-musl");
        let mut header = [0u8; 20];
        header[..4].copy_from_slice(b"\x7fELF");
        header[18] = 62;
        std::fs::write(&binary, header).unwrap();
        chmod(&dir, 0o755);
        chmod(&binary, 0o755);
        for chosen in [&dir, &binary] {
            let found = find_binary(Some(chosen), "x86_64").unwrap().unwrap();
            assert_eq!(found, binary.canonicalize().unwrap());
            assert_eq!(read_binary(&found).unwrap(), header);
        }
        assert_eq!(find_binary(Some(&dir), "aarch64"), Ok(None));
        for (path, mode) in [
            (&binary, 0o775),
            (&binary, 0o757),
            (&dir, 0o775),
            (&dir, 0o777),
        ] {
            chmod(path, mode);
            let error = find_binary(Some(&dir), "x86_64").unwrap_err();
            assert!(error.contains("chmod go-w"), "{error}");
            chmod(path, 0o755);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_current_directory_is_not_searched() {
        for dir in default_dirs(Path::new("/opt/twc/bin")) {
            assert!(dir.starts_with("/opt/twc/bin"), "{dir:?}");
        }
    }

    #[test]
    fn progress_lines_become_a_bar_and_leave_the_log() {
        let mut lines = b"Log: /x\n@progress 0.250 Unpacking mc\n@progr".to_vec();
        let taken = take_lines(&mut lines, Marks::Progress);
        assert_eq!(taken.text, "Log: /x\n");
        assert_eq!(
            taken.progress,
            Some(json!({"share": 0.25, "text": "Unpacking mc"}))
        );
        lines.extend_from_slice(b"ess 7 too much\nDone\n");
        let taken = take_lines(&mut lines, Marks::Progress);
        assert_eq!((taken.text.as_str(), taken.progress), ("Done\n", None));
        assert!(lines.is_empty());
    }

    #[test]
    fn steps_and_early_results_come_from_the_error_output() {
        let mut lines =
            b"@step updates\n@partial {\"update_count\":3}\n@step <b>\nwarning\n@partial [1]\n"
                .to_vec();
        let taken = take_lines(&mut lines, Marks::Steps);
        assert_eq!(taken.text, "warning\n");
        assert_eq!(taken.step, Some("updates"), "an unknown step is ignored");
        assert_eq!(json!(taken.partial), json!({"update_count": 3}));
    }

    #[test]
    fn a_waiting_job_can_be_cancelled_and_is_not_doubled() {
        let dir = temp();
        let app = Arc::new(App::new(dir.clone(), None));
        let id = app
            .put_server(&json!({"host":"web1.invalid","auth":"agent"}))
            .unwrap();
        let lock = Arc::clone(locked(&app.inner).locks.entry(id).or_default());
        let held = lock.write().unwrap_or_else(|e| e.into_inner());
        let request = json!({"action":"connect","servers":[id]});
        let job = app.start(&request).unwrap()[0];
        assert_eq!(app.start(&request).unwrap(), [job], "a second click");
        app.cancel(job).unwrap();
        assert!(app.cancel(job).is_err() && !app.busy());
        assert_ne!(
            app.start(&request).unwrap()[0],
            job,
            "it may be asked again"
        );
        app.cancel(app.snapshot()["jobs"][1]["id"].as_u64().unwrap())
            .unwrap();
        drop(held);
        // The waiting thread leaves the cancelled job as it is.
        std::thread::sleep(Duration::from_millis(100));
        let job = app.job(job).unwrap();
        assert_eq!((job.state, job.kind, job.began), ("failed", "cancelled", 0));
        assert_eq!(app.snapshot()["servers"][0]["state"], "new");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_public_or_missing_key_is_refused_with_a_reason() {
        let dir = temp();
        let app = App::new(dir.clone(), None);
        let add = |path: &Path| {
            app.put_server(&json!({"host":"web1","auth":"key","key_path":path.to_str().unwrap()}))
        };
        let private = dir.join("id");
        let public = dir.join("id.pub");
        let renamed = dir.join("copy");
        std::fs::write(&private, "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
        std::fs::write(&public, "ssh-ed25519 AAAA x\n").unwrap();
        std::fs::copy(&public, &renamed).unwrap();
        for bad in [&public, &renamed] {
            assert!(add(bad).unwrap_err().starts_with("key-public:"), "{bad:?}");
        }
        assert!(
            add(&dir.join("nothing"))
                .unwrap_err()
                .starts_with("key-missing:")
        );
        assert!(add(&dir).unwrap_err().starts_with("key-missing:"));
        assert!(app.snapshot()["servers"].as_array().unwrap().is_empty());
        let id = add(&private).unwrap();
        // Removed after it was saved: said again at connect time.
        std::fs::remove_file(&private).unwrap();
        let server = locked(&app.inner).servers[0].clone();
        assert_eq!(server.id, id);
        assert!(server.target().err().unwrap().starts_with("key-missing:"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(version_key("/d/tw-0.10.0-x86_64") > version_key("/d/tw-0.9.0-x86_64"));
    }

    #[test]
    fn a_refused_request_starts_no_job() {
        let dir = temp();
        let app = Arc::new(App::new(dir.clone(), None));
        let id = app
            .put_server(&json!({"host":"web1","auth":"agent"}))
            .unwrap();
        let request =
            json!({"action":"upgrade","servers":[id],"params":{"mode":"all"},"consent":[]});
        assert!(app.start(&request).is_err());
        assert!(!app.busy() && app.snapshot()["jobs"].as_array().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn probe_answers_are_read_and_checked() {
        let p = parse_probe(
            "noise\nTWC uid 1000\nTWC system Linux\nTWC arch aarch64\nTWC host vm\nTWC os Ubuntu 24.04\nTWC sudo password\n",
        )
        .unwrap();
        assert_eq!(
            (p.sudo, p.arch.as_str(), p.os.as_str()),
            ("password", "aarch64", "Ubuntu 24.04")
        );
        assert!(parse_probe("TWC uid 0\nTWC system Darwin\nTWC arch arm64\n").is_err());
        assert!(parse_probe("TWC uid 0\nTWC system Linux\nTWC arch riscv64\n").is_err());
    }
}
