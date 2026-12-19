//! Everything that goes through the system `ssh`: options, passwords, host keys and the
//! remote script that runs a temporary copy of `ht`.
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

pub const ASKPASS_MARK: &str = "TWC_ASKPASS";
const ENV_PASSWORD: &str = "TWC_ASKPASS_PASSWORD";
const ENV_PASSPHRASE: &str = "TWC_ASKPASS_PASSPHRASE";
const ENV_LOGIN: &str = "TWC_ASKPASS_LOGIN";
const ENV_DIRECT: &str = "TWC_ASKPASS_DIRECT";

/// A password kept in memory only. It never appears in debug output.
#[derive(Clone, Default)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: &str) -> Result<Self, String> {
        // Passwords are sent to `sudo -S` as one line.
        if value.len() > 1024 || value.contains(['\n', '\r', '\0']) {
            return Err("A password must be one line of at most 1024 characters".into());
        }
        Ok(Self(value.to_owned()))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

#[derive(Clone, Debug)]
pub enum Auth {
    /// The ssh agent and the default keys.
    Agent,
    Password(Secret),
    Key {
        path: String,
        passphrase: Secret,
    },
}

#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub port: Option<u16>,
    pub user: String,
    pub auth: Auth,
    /// Another server to go through: `[user@]host[:port]`, or empty.
    pub jump: String,
}

pub fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".:-_".contains(c))
}

pub fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= 64
        && !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Quotes one word for a POSIX shell.
pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Extra ssh options from `TWC_SSH_CONFIG`, so that tests can leave the user's files alone.
fn base_command() -> Command {
    let mut command = Command::new("ssh");
    crate::quiet(&mut command);
    if let Some(config) = std::env::var_os("TWC_SSH_CONFIG") {
        command.arg("-F").arg(config);
    }
    command
}

/// `[user@]host[:port]` for a jump server; the parts are checked like any address.
pub fn valid_jump(jump: &str) -> bool {
    let (user, rest) = jump.split_once('@').unwrap_or(("", jump));
    let (host, port) = match rest.matches(':').count() {
        1 => rest.split_once(':').unwrap_or((rest, "")),
        _ => (rest, ""),
    };
    (user.is_empty() || valid_user(user))
        && valid_host(host)
        && (port.is_empty() || port.parse::<u16>().is_ok_and(|p| p != 0))
}

fn destination(command: &mut Command, target: &Target) {
    // Only a checked word, and only after the option letter: it cannot become another option.
    if !target.jump.is_empty() && valid_jump(&target.jump) {
        command.arg("-J").arg(&target.jump);
    }
    command.arg("-l").arg(&target.user);
    if let Some(port) = target.port {
        command.arg("-p").arg(port.to_string());
    }
    command.arg("--").arg(&target.host);
}

fn options(command: &mut Command, list: &[&str]) {
    for option in list {
        command.arg("-o").arg(option);
    }
}

/// How long to wait for a server to answer, and how often to ask a quiet one if it is alive:
/// seconds, set from the settings window.
pub static CONNECT_TIMEOUT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(15);
pub static KEEP_ALIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(15);

/// Options for every connection.
fn common() -> Vec<String> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut list = vec![
        format!(
            "ConnectTimeout={}",
            CONNECT_TIMEOUT.load(Relaxed).clamp(3, 120)
        ),
        format!(
            "ServerAliveInterval={}",
            KEEP_ALIVE.load(Relaxed).clamp(5, 120)
        ),
    ];
    list.extend(FIXED.iter().map(|o| (*o).to_owned()));
    list
}

const FIXED: [&str; 7] = [
    "ServerAliveCountMax=4",
    "ForwardAgent=no",
    "ForwardX11=no",
    "ClearAllForwardings=yes",
    "PermitLocalCommand=no",
    "RemoteCommand=none",
    "RequestTTY=no",
];

/// What `ssh -G` says about a destination after reading the configuration files.
#[derive(Debug, Default)]
pub struct Resolved {
    pub hostname: String,
    pub known_hosts: Option<PathBuf>,
    pub jump: bool,
}

pub fn parse_resolved(text: &str) -> Resolved {
    let mut out = Resolved::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        match key {
            "hostname" => out.hostname = value.to_owned(),
            "userknownhostsfile" => {
                out.known_hosts = value
                    .split_whitespace()
                    .next()
                    .filter(|v| *v != "none")
                    .map(expand_home);
            }
            "proxyjump" | "proxycommand" => out.jump |= value != "none",
            _ => {}
        }
    }
    out
}

pub fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(path),
    }
}

pub fn resolve(target: &Target) -> Result<Resolved, String> {
    let mut command = base_command();
    command.arg("-G");
    destination(&mut command, target);
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run ssh: {e}"))?;
    Ok(parse_resolved(&String::from_utf8_lossy(&out.stdout)))
}

/// Should this prompt of ssh be answered, and with what? Anything unexpected gets no answer,
/// so that a password is never given to a jump host or to a different server.
pub fn answer(
    prompt: &str,
    login: &str,
    direct: bool,
    password: Option<&str>,
    passphrase: Option<&str>,
) -> Option<String> {
    let lower = prompt.to_ascii_lowercase();
    // ssh writes this prompt itself; a server's own prompts start with its (user@host).
    if lower.starts_with("enter passphrase for key ") {
        return passphrase.filter(|p| !p.is_empty()).map(str::to_owned);
    }
    let password = password.filter(|p| !p.is_empty())?;
    let login = login.to_ascii_lowercase();
    let ours = lower.trim_end() == format!("{login}'s password:")
        || (lower.starts_with(&format!("({login}) ")) && lower.contains("password"))
        || (direct && lower.trim_end() == "password:");
    ours.then(|| password.to_owned())
}

/// The askpass side: ssh runs this program with the prompt as the only argument.
pub fn askpass() -> i32 {
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let get = |name: &str| std::env::var(name).ok();
    let logins = get(ENV_LOGIN).unwrap_or_default();
    let direct = get(ENV_DIRECT).is_some_and(|v| v == "1");
    let reply = logins.split('\n').find_map(|login| {
        answer(
            &prompt,
            login,
            direct,
            get(ENV_PASSWORD).as_deref(),
            get(ENV_PASSPHRASE).as_deref(),
        )
    });
    match reply {
        Some(reply) => {
            println!("{reply}");
            0
        }
        None => 1,
    }
}

/// A private directory for the sockets of shared connections, made once per run. Its path is
/// short: a socket path may not be longer than about a hundred characters.
#[cfg(unix)]
fn control_dir() -> Option<&'static Path> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = PathBuf::from(format!("/tmp/twc-{}", crate::random_hex(4)));
        std::fs::create_dir(&dir).ok()?;
        private(&dir, 0o700).ok()?;
        Some(dir)
    })
    .as_deref()
}

/// Connection sharing: the first command of a server logs in, the next ones for two minutes
/// use that connection and start at once (kept for ten idle minutes). It is not used where a new login is the point:
/// "confirm from a new session" must prove that a new login works.
fn sharing(command: &mut Command, share: bool) {
    #[cfg(unix)]
    if share && let Some(dir) = control_dir() {
        options(
            command,
            &[
                // `ht` is sent with every task; compressed it takes less than half the time.
                "Compression=yes",
                "ControlMaster=auto",
                "ControlPersist=600",
                &format!("ControlPath={}/%C", dir.display()),
            ],
        );
        return;
    }
    let _ = share;
    options(
        command,
        &["Compression=yes", "ControlMaster=no", "ControlPath=none"],
    );
}

/// An `ssh` command for one connection, without the remote command.
/// An interactive login, for a terminal of the person's own: the remote side gets a terminal.
pub fn shell(target: &Target) -> Result<Command, String> {
    let mut command = command(target, true, true)?;
    destination(&mut command, target);
    Ok(command)
}

/// An `ssh -N` that holds one forwarding open: `("-L", "127.0.0.1:8080:host:80")`.
pub fn tunnel(target: &Target, forward: (&str, String)) -> Result<Command, String> {
    let mut command = build(target, false, false, true)?;
    command.arg("-N");
    options(&mut command, &["ExitOnForwardFailure=yes"]);
    command.arg(forward.0).arg(forward.1);
    destination(&mut command, target);
    Ok(command)
}

fn command(target: &Target, share: bool, terminal: bool) -> Result<Command, String> {
    build(target, share, terminal, false)
}

fn build(
    target: &Target,
    share: bool,
    terminal: bool,
    forwarding: bool,
) -> Result<Command, String> {
    let resolved = resolve(target)?;
    let mut command = base_command();
    command.args([if terminal { "-tt" } else { "-T" }, "-C"]);
    // Every connection refuses forwardings, except the one that exists to hold them.
    for option in common() {
        if forwarding && option.starts_with("ClearAllForwardings") {
            continue;
        }
        options(&mut command, &[option.as_str()]);
    }
    sharing(&mut command, share);
    options(
        &mut command,
        &["StrictHostKeyChecking=yes", "NumberOfPasswordPrompts=1"],
    );
    let mut password = None;
    let mut passphrase = None;
    match &target.auth {
        Auth::Agent => options(&mut command, &["BatchMode=yes"]),
        Auth::Password(secret) => {
            options(
                &mut command,
                &[
                    "PubkeyAuthentication=no",
                    "PreferredAuthentications=password,keyboard-interactive",
                ],
            );
            password = Some(secret);
        }
        Auth::Key {
            path,
            passphrase: secret,
        } => {
            options(
                &mut command,
                &[
                    "IdentitiesOnly=yes",
                    "PasswordAuthentication=no",
                    "KbdInteractiveAuthentication=no",
                ],
            );
            command.arg("-i").arg(expand_home(path));
            passphrase = Some(secret);
        }
    }
    if password.is_some() || passphrase.is_some() {
        let own = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut logins = format!("{}@{}", target.user, target.host);
        if !resolved.hostname.is_empty() && resolved.hostname != target.host {
            logins.push_str(&format!("\n{}@{}", target.user, resolved.hostname));
        }
        command
            .env("SSH_ASKPASS", own)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(ASKPASS_MARK, "1")
            .env(ENV_LOGIN, logins)
            .env(ENV_DIRECT, if resolved.jump { "0" } else { "1" });
        // Older ssh versions only use askpass when a display is set.
        if std::env::var_os("DISPLAY").is_none() {
            command.env("DISPLAY", ":0");
        }
        if let Some(p) = password {
            command.env(ENV_PASSWORD, p.expose());
        }
        if let Some(p) = passphrase {
            command.env(ENV_PASSPHRASE, p.expose());
        }
    }
    Ok(command)
}

pub struct Outcome {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

// Room for a downloaded file of 20 MB as base64.
const OUTPUT_LIMIT: usize = 32 * 1024 * 1024;

/// Runs `remote` on the target, feeding it `input`. `progress` sees output as it arrives;
/// its first argument is true for the error stream.
pub fn run(
    target: &Target,
    remote: &str,
    input: Vec<u8>,
    timeout: Duration,
    share: bool,
    progress: &mut dyn FnMut(bool, &[u8]),
) -> Result<Outcome, String> {
    let gate = gate(target);
    let _entry = enter(&gate);
    let mut share = share;
    let mut attempt = 0;
    loop {
        let out = run_once(target, remote, input.clone(), timeout, share, progress)?;
        attempt += 1;
        if attempt >= 3 || !transient(&out) {
            return Ok(out);
        }
        // A shared connection that died is not tried again; a server that is busy gets a pause.
        share = false;
        std::thread::sleep(Duration::from_millis(700 * attempt));
    }
}

/// A connection that never got as far as running the command: the server cut it during the
/// key exchange (too many logins at once, a rate limit) or the shared connection was gone.
/// Nothing was run, so the command can be sent again.
fn transient(out: &Outcome) -> bool {
    out.code == Some(255)
        && out.stdout.is_empty()
        && (out.stderr.contains("kex_exchange_identification")
            || out.stderr.contains("mux_client_request_session")
                && out.stderr.lines().all(|l| {
                    l.contains("mux_client")
                        || l.contains("kex_exchange_identification")
                        || l.starts_with("Connection reset by")
                        || l.trim().is_empty()
                }))
}

fn run_once(
    target: &Target,
    remote: &str,
    input: Vec<u8>,
    timeout: Duration,
    share: bool,
    progress: &mut dyn FnMut(bool, &[u8]),
) -> Result<Outcome, String> {
    let mut command = command(target, share, false)?;
    destination(&mut command, target);
    command.arg(remote);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run ssh: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no input pipe")?;
    // A failed login closes the pipe early; the exit status reports that.
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let (sender, receiver) = mpsc::channel::<(bool, Vec<u8>)>();
    let pipes: [(bool, Box<dyn Read + Send>); 2] = [
        (
            false,
            Box::new(child.stdout.take().ok_or("no output pipe")?),
        ),
        (true, Box::new(child.stderr.take().ok_or("no error pipe")?)),
    ];
    for (is_error, mut pipe) in pipes {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 || sender.send((is_error, chunk[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
    }
    drop(sender);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let started = Instant::now();
    loop {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok((is_error, data)) => {
                progress(is_error, &data);
                let into = if is_error { &mut stderr } else { &mut stdout };
                if into.len() < OUTPUT_LIMIT {
                    into.extend_from_slice(&data);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "no result after {} s; the connection was closed",
                timeout.as_secs()
            ));
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok(Outcome {
        code: status.code(),
        stdout,
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

/// Why a connection failed, for the interface to react to.
pub fn failure_kind(stderr: &str) -> &'static str {
    if stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        "hostkey-changed"
    } else if stderr.contains("Host key verification failed") {
        "hostkey"
    } else if stderr.contains("Permission denied") {
        "auth"
    } else if stderr.contains("Could not resolve hostname") {
        "dns"
    } else if stderr.contains("Connection refused") {
        "refused"
    } else if stderr.contains("timed out") || stderr.contains("Operation timed out") {
        "timeout"
    } else if stderr.contains("No route to host") || stderr.contains("Network is unreachable") {
        "noroute"
    } else if stderr.contains("kex_exchange_identification")
        || stderr.contains("Connection reset")
        || stderr.contains("Connection closed by")
        || stderr.contains("mux_client")
        || stderr.contains("Broken pipe")
    {
        "reset"
    } else {
        "connect"
    }
}

/// Failures that mean "the server could not be reached", as opposed to "it answered and said no".
pub fn is_unreachable(kind: &str) -> bool {
    matches!(
        kind,
        "connect" | "dns" | "refused" | "timeout" | "noroute" | "reset"
    )
}

/// Most new connections to one server at a time: a server (or its fail2ban, `MaxStartups`)
/// that sees a burst of logins cuts some of them during the key exchange.
const PER_SERVER: usize = 2;

type Gate = std::sync::Arc<(std::sync::Mutex<usize>, std::sync::Condvar)>;

struct Entry<'a>(&'a Gate);

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        let mut used = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        *used -= 1;
        self.0.1.notify_one();
    }
}

fn gate(target: &Target) -> Gate {
    static GATES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Gate>>> =
        std::sync::OnceLock::new();
    let key = format!(
        "{}@{}:{}",
        target.user,
        target.host,
        target.port.unwrap_or(22)
    );
    GATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_default()
        .clone()
}

fn enter(gate: &Gate) -> Entry<'_> {
    let mut used = gate.0.lock().unwrap_or_else(|e| e.into_inner());
    while *used >= PER_SERVER {
        used = gate.1.wait(used).unwrap_or_else(|e| e.into_inner());
    }
    *used += 1;
    Entry(gate)
}

/// A server key waiting for the person's decision.
#[derive(Clone, Debug)]
pub struct HostKey {
    pub lines: String,
    pub fingerprints: Vec<String>,
    pub file: PathBuf,
}

/// Fetches the key the server offers, without logging in, so that its fingerprint can be shown.
pub fn scan_host_key(target: &Target) -> Result<HostKey, String> {
    let resolved = resolve(target)?;
    let dir = std::env::temp_dir().join(format!("twc-key-{}", crate::random_hex(12)));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let scanned = scan_into(target, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    let (lines, fingerprints) = scanned?;
    Ok(HostKey {
        lines,
        fingerprints,
        file: resolved
            .known_hosts
            .unwrap_or_else(|| home().join(".ssh").join("known_hosts")),
    })
}

fn scan_into(target: &Target, dir: &Path) -> Result<(String, Vec<String>), String> {
    let file = dir.join("known_hosts");
    let mut command = base_command();
    command.arg("-T");
    for option in common() {
        options(&mut command, &[option.as_str()]);
    }
    options(
        &mut command,
        &[
            "BatchMode=yes",
            "StrictHostKeyChecking=accept-new",
            "HashKnownHosts=no",
            "UpdateHostKeys=no",
            "PubkeyAuthentication=no",
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
            "PreferredAuthentications=none",
        ],
    );
    command
        .arg("-o")
        .arg(format!("UserKnownHostsFile=\"{}\"", file.to_string_lossy()));
    command.arg("-o").arg(format!(
        "GlobalKnownHostsFile=\"{}\"",
        dir.join("none").to_string_lossy()
    ));
    destination(&mut command, target);
    command.arg("true");
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run ssh: {e}"))?;
    let lines = std::fs::read_to_string(&file).map_err(|_| {
        format!(
            "the server sent no key: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )
    })?;
    let listed = crate::quiet(&mut Command::new("ssh-keygen"))
        .arg("-lf")
        .arg(&file)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run ssh-keygen: {e}"))?;
    let fingerprints: Vec<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(str::to_owned)
        .collect();
    if fingerprints.is_empty() {
        return Err("ssh-keygen could not read the server key".into());
    }
    Ok((lines, fingerprints))
}

/// The person accepted the fingerprint: remember exactly the key that was shown.
pub fn trust(key: &HostKey) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = key.file.parent()
            && !dir.exists()
        {
            std::fs::create_dir_all(dir)?;
            private(dir, 0o700)?;
        }
        let old = std::fs::read(&key.file).unwrap_or_default();
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&key.file)?;
        if !old.is_empty() && !old.ends_with(b"\n") {
            file.write_all(b"\n")?;
        }
        file.write_all(key.lines.as_bytes())
    };
    write().map_err(|e| format!("could not write {}: {e}", key.file.display()))
}

pub fn private(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// Where a copy of `ht` stays between tasks: only root can write there.
const STORE: &str = "/var/lib/hosttuner/bin";

/// The exit status of `stored_script` when the server has no copy of this build yet.
pub const NOT_STORED: i32 = 94;

/// The name a build is kept under: a different build gets a different name.
pub fn stored_name(binary: &[u8]) -> String {
    use std::hash::Hasher;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    hash.write(binary);
    format!("tw-{:016x}-{}", hash.finish(), binary.len())
}

fn skip_to(marker: &str) -> String {
    format!(
        r#"line=
while IFS= read -r line; do [ "$line" = {marker} ] && break; done
[ "$line" = {marker} ] || exit 95"#
    )
}

fn quoted(args: &[String]) -> String {
    args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

/// Runs the copy that is already on the server; nothing is sent but the typed consent words.
pub fn stored_script(marker: &str, name: &str, size: usize, args: &[String]) -> String {
    let (skip, args) = (skip_to(marker), quoted(args));
    format!(
        r#"{skip}
bin={STORE}/{name}
[ -f "$bin" ] && [ -x "$bin" ] && [ "$(wc -c < "$bin")" -eq {size} ] || exit {NOT_STORED}
umask 022
echo "@step run" >&2
exec "$bin" {args}
"#
    )
}

/// The script that receives `ht` on its standard input and runs it. It runs as root and
/// receives the file in a directory only root can open, so nobody can swap it; a copy is
/// then kept for the next tasks. After the binary the rest of the input goes to `ht`: these
/// are the typed consent words.
pub fn payload_script(marker: &str, size: usize, name: &str, args: &[String]) -> String {
    let (skip, args) = (skip_to(marker), quoted(args));
    format!(
        r#"umask 077
{skip}
dir=
for base in /var/tmp /run /root /tmp; do
  d=$(mktemp -d "$base/tw-client.XXXXXXXX" 2>/dev/null) || continue
  printf '#!/bin/sh\n' > "$d/probe"
  chmod 700 "$d/probe"
  if "$d/probe" 2>/dev/null; then dir=$d; break; fi
  rm -rf "$d"
done
[ -n "$dir" ] || {{ echo "no directory to run ht from" >&2; exit 97; }}
trap 'rm -rf "$dir"' EXIT
trap 'exit 98' HUP INT TERM
head -c {size} > "$dir/ht"
[ "$(wc -c < "$dir/ht")" -eq {size} ] || {{ echo "ht was not copied completely" >&2; exit 96; }}
chmod 700 "$dir/ht"
# The strict mask was for the copy. apt, packages and ht itself need the usual one.
umask 022
# Keep it, with the two builds before it. Not being able to is no reason to stop.
if [ "$(id -u)" = 0 ] && mkdir -p {STORE} 2>/dev/null; then
  chmod 700 {STORE}/.. 2>/dev/null
  cp "$dir/ht" "{STORE}/.new.$$" 2>/dev/null && chmod 755 "{STORE}/.new.$$" && mv -f "{STORE}/.new.$$" "{STORE}/{name}"
  rm -f "{STORE}/.new.$$"
  ls -t {STORE}/tw-* 2>/dev/null | tail -n +4 | while IFS= read -r old; do rm -f "$old"; done
fi
echo "@step run" >&2
"$dir/ht" {args}
"#
    )
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_tunnel_command_holds_one_forwarding_and_runs_nothing() {
        let target = Target {
            host: "127.0.0.1".into(),
            port: Some(22),
            user: "root".into(),
            auth: Auth::Agent,
            jump: String::new(),
        };
        let c = tunnel(&target, ("-L", "127.0.0.1:8080:db:5432".into())).unwrap();
        let args: Vec<String> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let has = |a: &str| args.iter().any(|x| x == a);
        assert!(has("-N") && has("-L") && has("127.0.0.1:8080:db:5432"));
        assert!(has("ExitOnForwardFailure=yes"));
        assert!(!args.iter().any(|x| x.starts_with("ClearAllForwardings")));
        // The address stays behind `--`, so it can never be read as an option.
        let dash = args.iter().position(|x| x == "--").unwrap();
        assert_eq!(args[dash + 1], "127.0.0.1");
        // Ordinary connections still refuse forwardings.
        let plain = command(&target, false, false).unwrap();
        assert!(
            plain
                .get_args()
                .any(|a| a.to_string_lossy() == "ClearAllForwardings=yes")
        );
    }
    use super::*;

    #[test]
    fn a_shell_names_the_server_it_goes_to() {
        let target = Target {
            host: "web1.example".into(),
            port: Some(2222),
            user: "admin".into(),
            auth: Auth::Agent,
            jump: String::new(),
        };
        let command = shell(&target).unwrap();
        let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(args.first().map(AsRef::as_ref), Some("-tt"));
        let end = ["-l", "admin", "-p", "2222", "--", "web1.example"];
        assert!(args.ends_with(&end.map(Into::into)), "{args:?}");
    }

    #[test]
    fn a_jump_server_goes_before_the_login_and_only_when_it_is_valid() {
        let mut target = Target {
            host: "db.internal".into(),
            port: None,
            user: "root".into(),
            auth: Auth::Agent,
            jump: "ops@bastion.example:2222".into(),
        };
        let args = |t: &Target| -> Vec<String> {
            shell(t)
                .unwrap()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let a = args(&target);
        let j = a.iter().position(|x| x == "-J").unwrap();
        assert_eq!(a[j + 1], "ops@bastion.example:2222");
        assert!(j < a.iter().position(|x| x == "--").unwrap());
        for bad in ["-oProxyCommand=x", "a b", "ops@", "h:0", "h:99999", "u@-h"] {
            assert!(!valid_jump(bad), "{bad}");
            target.jump = bad.into();
            assert!(!args(&target).iter().any(|x| x == "-J"), "{bad}");
        }
        assert!(valid_jump("bastion") && valid_jump("fe80::1") && valid_jump("u@h:22"));
    }

    #[test]
    fn hosts_and_users_cannot_become_options_or_shell() {
        for good in ["web1", "10.0.0.5", "fe80::1", "a-b.example.com"] {
            assert!(valid_host(good), "{good}");
        }
        for bad in ["", "-oProxyCommand=x", "a b", "a;b", "$(x)", "u@h"] {
            assert!(!valid_host(bad), "{bad:?}");
        }
        assert!(valid_user("root") && valid_user("deploy_1"));
        for bad in ["", "-l", "a b", "a'b", "a@b"] {
            assert!(!valid_user(bad), "{bad:?}");
        }
        assert!(Secret::new("p4ss word'\"$").is_ok());
        assert!(Secret::new("a\nb").is_err());
    }

    #[test]
    fn a_password_is_only_given_to_the_chosen_server() {
        let ask = |prompt| answer(prompt, "root@web1", false, Some("pw"), Some("phrase"));
        assert_eq!(ask("root@web1's password: ").as_deref(), Some("pw"));
        assert_eq!(ask("(root@web1) Password: ").as_deref(), Some("pw"));
        assert_eq!(ask("root@jump's password: "), None);
        assert_eq!(ask("Password: "), None, "a jump host is configured");
        assert_eq!(ask("Are you sure you want to continue connecting?"), None);
        assert_eq!(
            ask("Enter passphrase for key '/home/a/.ssh/id_ed25519': ").as_deref(),
            Some("phrase")
        );
        assert!(answer("Password:", "root@web1", true, Some("pw"), None).is_some());
        assert_eq!(ask("(root@jump) Enter your passphrase: "), None);
    }

    #[test]
    fn the_payload_quotes_every_argument() {
        assert_eq!(quote("a'b"), "'a'\\''b'");
        let script = payload_script("M", 3, "tw-x", &["x; rm -rf /".into(), "$(id)".into()]);
        assert!(script.contains("\"$dir/ht\" 'x; rm -rf /' '$(id)'"));
        assert!(script.contains("head -c 3"));
    }

    #[cfg(unix)]
    #[test]
    fn the_payload_runs_the_bytes_it_receives_and_cleans_up() {
        // A shell script stands in for the binary.
        let tool = b"#!/bin/sh\nread word; echo \"$1 $word $(dirname \"$0\") $(umask)\"\n";
        let script = payload_script("MARK", tool.len(), "tw-test", &["hello".into()]);
        let mut child = Command::new("sh")
            .args(["-c", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = b"a password line\nMARK\n".to_vec();
        input.extend_from_slice(tool);
        input.extend_from_slice(b"APPLY\n");
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        let mut words = text.split_whitespace();
        assert_eq!(words.next(), Some("hello"));
        assert_eq!(words.next(), Some("APPLY"));
        let dir = words.next().unwrap();
        assert_eq!(
            words.next(),
            Some("0022"),
            "apt must not inherit a strict mask"
        );
        assert!(dir.contains("tw-client."));
        assert!(!Path::new(dir).exists(), "the temporary copy is removed");
    }

    #[test]
    fn resolved_settings_and_failures_are_recognised() {
        let r = parse_resolved(
            "user root\nhostname 10.0.0.1\nuserknownhostsfile ~/.ssh/known_hosts ~/.ssh/known_hosts2\nproxyjump jump\n",
        );
        assert_eq!(r.hostname, "10.0.0.1");
        assert!(r.jump && r.known_hosts.unwrap().ends_with(".ssh/known_hosts"));
        assert_eq!(failure_kind("Host key verification failed."), "hostkey");
        assert_eq!(
            failure_kind("x: Permission denied (publickey,password)."),
            "auth"
        );
        assert_eq!(
            failure_kind("ssh: connect to host x port 22: Connection refused"),
            "refused"
        );
        assert_eq!(
            failure_kind("kex_exchange_identification: read: Connection reset by peer"),
            "reset"
        );
        assert_eq!(failure_kind("ssh: Could not resolve hostname nope"), "dns");
        assert_eq!(
            failure_kind("ssh: connect to host x port 22: Operation timed out"),
            "timeout"
        );
        assert_eq!(failure_kind("something else"), "connect");
        let cut = |stderr: &str, stdout: &[u8]| Outcome {
            code: Some(255),
            stdout: stdout.to_vec(),
            stderr: stderr.to_owned(),
        };
        let seen = "mux_client_request_session: read from master failed: Broken pipe\nkex_exchange_identification: read: Connection reset by peer\nConnection reset by 1.2.3.4 port 22\n";
        assert!(transient(&cut(seen, b"")));
        assert!(!transient(&cut(seen, b"partial")));
        assert!(!transient(&cut("Permission denied (publickey).", b"")));
    }
}
