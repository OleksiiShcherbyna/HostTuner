//! Security fixes, applied one at a time. Each fix is one drop-in file for sshd with a preview,
//! a validation by `sshd -t`, a persistent rollback timer and a confirmation from a NEW session.
//! HostTuner never edits the main sshd_config and never overwrites a file it did not write.
use crate::{apply::OperationLock, network_guard::RollbackGuard};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Seconds the administrator has to open a new session and confirm.
pub const CONFIRM_WINDOW: u64 = 300;
const HEADER: &str = "# Managed by HostTuner. Remove with: ht fix rollback ID\n";
/// The first line of files written before the rename.
const OLD_HEADER: &str = "# Managed by Tunewright. Remove with: tw fix rollback ID\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixKind {
    /// A drop-in file for sshd, with a timer and confirmation from a new session.
    Ssh,
    /// A drop-in file for apt that turns automatic security updates on. No lock-out risk.
    AutoUpdates,
    /// ufw: default deny for incoming traffic, allow what is listening now; timer and confirmation.
    Firewall,
}

pub struct FixInfo {
    pub kind: FixKind,
    pub id: &'static str,
    pub title: &'static str,
    pub settings: &'static [(&'static str, &'static str)],
    pub effect: &'static str,
    pub risk: &'static str,
}

pub const FIXES: [FixInfo; 4] = [
    FixInfo {
        kind: FixKind::Ssh,
        id: "ssh-root-login-off",
        title: "Turn off root login over SSH",
        settings: &[("PermitRootLogin", "no")],
        effect: "Nobody can log in as root over SSH. Administrators use their own account and sudo.",
        risk: "If root is the only account you can log in with, you lose SSH access. HostTuner refuses when no other admin account exists.",
    },
    FixInfo {
        kind: FixKind::Ssh,
        id: "ssh-password-off",
        title: "Turn off password login over SSH",
        settings: &[
            ("PasswordAuthentication", "no"),
            ("KbdInteractiveAuthentication", "no"),
        ],
        effect: "Only SSH keys can log in. Password guessing attacks stop working.",
        risk: "If your key does not work you lose SSH access. HostTuner requires a key login seen in the log and a typed confirmation, and rolls back unless you confirm from a NEW session.",
    },
    FixInfo {
        kind: FixKind::AutoUpdates,
        id: "auto-updates-on",
        title: "Turn on automatic security updates",
        settings: &[
            ("APT::Periodic::Update-Package-Lists", "1"),
            ("APT::Periodic::Unattended-Upgrade", "1"),
        ],
        effect: "The package list is refreshed daily and security updates are installed by the unattended-upgrades package. HostTuner does not install that package and never reboots.",
        risk: "An update can restart a service or, rarely, break an application. Kernel updates still need a manual reboot. Do not use it on a node where an unplanned restart of a client or validator is not acceptable.",
    },
    FixInfo {
        kind: FixKind::Firewall,
        id: "firewall-ufw",
        title: "Turn on the ufw firewall (allow what is listening now)",
        settings: &[],
        effect: "Incoming connections are denied except to the ports that listen on a public address right now (SSH included). Outgoing traffic stays allowed.",
        risk: "A service that is not listening yet, or a port that is only opened later, is blocked. Containers that publish ports bypass or conflict with ufw. If SSH is not confirmed from a NEW session in time, the firewall is switched off again automatically.",
    },
];

pub fn info(id: &str) -> anyhow::Result<&'static FixInfo> {
    FIXES.iter().find(|f| f.id == id).ok_or_else(|| {
        anyhow::anyhow!(
            "Unknown fix `{id}`. Known fixes: {}",
            FIXES.iter().map(|f| f.id).collect::<Vec<_>>().join(", ")
        )
    })
}

/// What the machine can tell us; a fake in tests, the real system in production.
pub trait SshControl {
    /// `sshd -t`: is the whole configuration valid?
    fn validate(&self) -> anyhow::Result<()>;
    /// Make the running server read the file again. Existing sessions stay open.
    fn reload(&self) -> anyhow::Result<()>;
    /// `sshd -T`: the settings sshd really uses (lowercase keys and values).
    fn effective(&self) -> anyhow::Result<BTreeMap<String, String>>;
    /// Did a login with an SSH key succeed recently (from the log)?
    fn key_login_seen(&self) -> bool;
    // The firewall part. The defaults refuse, so a control that only knows sshd cannot touch ufw.
    fn ufw_installed(&self) -> bool {
        false
    }
    /// Is ufw enabled right now?
    fn ufw_active(&self) -> anyhow::Result<bool> {
        anyhow::bail!("ufw is not available")
    }
    /// Rules already added (even while ufw is off), as `ufw show added` prints them.
    fn ufw_added(&self) -> anyhow::Result<String> {
        anyhow::bail!("ufw is not available")
    }
    /// Run `ufw` with fixed arguments, for example `["allow", "22/tcp"]`.
    fn ufw(&self, _args: &[&str]) -> anyhow::Result<String> {
        anyhow::bail!("ufw is not available")
    }
    /// Ports listening on a non-loopback address: (protocol, port).
    fn listening(&self) -> anyhow::Result<Vec<(String, u16)>> {
        anyhow::bail!("listening ports are not available")
    }
}

/// Parses `ss -H -tuln` into (protocol, port) for non-loopback listeners.
pub fn parse_ss(text: &str) -> Vec<(String, u16)> {
    let mut out: Vec<(String, u16)> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 5 || !matches!(f[0], "tcp" | "udp") {
            continue;
        }
        let local = f[4];
        let Some((addr, port)) = local.rsplit_once(':') else {
            continue;
        };
        let addr = addr.trim_matches(|c| c == '[' || c == ']');
        let host = addr.split('%').next().unwrap_or(addr);
        if host.starts_with("127.") || host == "::1" || addr.ends_with("%lo") {
            continue;
        }
        let Ok(port) = port.parse::<u16>() else {
            continue;
        };
        let item = (f[0].to_owned(), port);
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out.sort();
    out
}

pub struct RealSsh;
impl SshControl for RealSsh {
    fn validate(&self) -> anyhow::Result<()> {
        let out = Command::new("/usr/sbin/sshd")
            .arg("-t")
            .output()
            .context("could not run sshd -t")?;
        anyhow::ensure!(
            out.status.success(),
            "sshd rejected the configuration: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    }
    fn reload(&self) -> anyhow::Result<()> {
        for unit in ["ssh", "sshd"] {
            let active = Command::new("/usr/bin/systemctl")
                .args(["is-active", "--quiet", unit])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()?;
            if active.success() {
                let out = Command::new("/usr/bin/systemctl")
                    .args(["reload", unit])
                    .output()?;
                anyhow::ensure!(
                    out.status.success(),
                    "could not reload {unit}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
                return Ok(());
            }
        }
        // Socket-activated sshd reads the file for every new connection.
        Ok(())
    }
    fn effective(&self) -> anyhow::Result<BTreeMap<String, String>> {
        let out = Command::new("/usr/sbin/sshd")
            .arg("-T")
            .output()
            .context("could not run sshd -T")?;
        anyhow::ensure!(
            out.status.success(),
            "sshd -T failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(parse_effective(&String::from_utf8_lossy(&out.stdout)))
    }
    fn ufw_installed(&self) -> bool {
        Path::new("/usr/sbin/ufw").exists()
    }
    fn ufw_active(&self) -> anyhow::Result<bool> {
        Ok(Self::ufw_run(&["status"])?.contains("Status: active"))
    }
    fn ufw_added(&self) -> anyhow::Result<String> {
        Self::ufw_run(&["show", "added"])
    }
    fn ufw(&self, args: &[&str]) -> anyhow::Result<String> {
        anyhow::ensure!(
            matches!(
                args.first().copied(),
                Some("allow" | "delete" | "default" | "--force" | "disable" | "enable")
            ),
            "ufw argument not allowed"
        );
        Self::ufw_run(args)
    }
    fn listening(&self) -> anyhow::Result<Vec<(String, u16)>> {
        let out = Command::new("/usr/bin/ss")
            .args(["-H", "-tuln"])
            .output()
            .context("could not run ss")?;
        anyhow::ensure!(out.status.success(), "ss failed");
        Ok(parse_ss(&String::from_utf8_lossy(&out.stdout)))
    }
    fn key_login_seen(&self) -> bool {
        // A listing asks this once for the preview and once for the conditions: ask the log once.
        static CACHE: std::sync::Mutex<Option<(std::time::Instant, bool)>> =
            std::sync::Mutex::new(None);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, seen)) = *cache
            && at.elapsed() < std::time::Duration::from_secs(20)
        {
            return seen;
        }
        let seen = key_login_in_journal();
        *cache = Some((std::time::Instant::now(), seen));
        seen
    }
}

/// Is there a successful key login in the last 7 days? On a server open to the internet the log
/// holds hundreds of thousands of lines from scanners, so it must not be read whole: the newest
/// match is enough, and the search stops there.
fn key_login_in_journal() -> bool {
    let fast = std::process::Command::new("/usr/bin/journalctl")
        .args([
            "-u",
            "ssh",
            "-u",
            "sshd",
            "--since",
            "-7d",
            "--grep",
            "Accepted publickey for ",
            "--reverse",
            "-n",
            "1",
            "-o",
            "cat",
            "--no-pager",
            "-q",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match fast {
        // Found, or not found (older systemd exits with 1 when nothing matches).
        Ok(out) if out.status.success() || out.status.code() == Some(1) => {
            has_key_login(&String::from_utf8_lossy(&out.stdout))
        }
        // This journalctl does not know --grep: read the log, as before.
        _ => ["ssh", "sshd"].iter().any(|unit| {
            crate::scan::fixed_command(
                "/usr/bin/journalctl",
                &[
                    "-u",
                    unit,
                    "--since",
                    "-7d",
                    "-o",
                    "cat",
                    "--no-pager",
                    "-q",
                ],
            )
            .is_some_and(|text| has_key_login(&text))
        }),
    }
}

impl RealSsh {
    fn ufw_run(args: &[&str]) -> anyhow::Result<String> {
        let out = Command::new("/usr/sbin/ufw")
            .args(args)
            .output()
            .context("could not run ufw")?;
        anyhow::ensure!(
            out.status.success(),
            "ufw {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

pub fn parse_effective(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(' ') {
            map.entry(k.to_lowercase())
                .or_insert_with(|| v.trim().to_lowercase());
        }
    }
    map
}

pub fn has_key_login(log: &str) -> bool {
    log.lines().any(|l| l.contains("Accepted publickey for "))
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FixJournal {
    pub id: String,
    pub fix: String,
    pub state: String,
    pub deadline_unix: u64,
    pub file: String,
    pub previous: Option<String>,
    /// Fix-specific notes needed to undo it: for the firewall, the rules added and the old policy.
    #[serde(default)]
    pub extra: Vec<String>,
}

fn dropin_path(root: &Path, fix: &str) -> PathBuf {
    root.join(format!("etc/ssh/sshd_config.d/00-tunewright-{fix}.conf"))
}
pub(crate) fn journal_dir(root: &Path) -> PathBuf {
    root.join("var/lib/hosttuner/fixes")
}
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}
pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

const APT_HEADER: &str = "// Managed by HostTuner. Remove with: ht fix rollback ID\n";
const OLD_APT_HEADER: &str = "// Managed by Tunewright. Remove with: tw fix rollback ID\n";

pub(crate) fn ours(text: &str) -> bool {
    text.starts_with(HEADER) || text.starts_with(OLD_HEADER)
}

fn ours_apt(text: &str) -> bool {
    text.starts_with(APT_HEADER) || text.starts_with(OLD_APT_HEADER)
}

fn apt_path(root: &Path) -> PathBuf {
    root.join("etc/apt/apt.conf.d/52tunewright-auto-upgrades")
}

pub fn dropin_text(fix: &FixInfo) -> String {
    if fix.kind == FixKind::AutoUpdates {
        let mut text = String::from(APT_HEADER);
        for (k, v) in fix.settings {
            text.push_str(&format!("{k} \"{v}\";\n"));
        }
        return text;
    }
    let mut text = String::from(HEADER);
    for (k, v) in fix.settings {
        text.push_str(&format!("{k} {v}\n"));
    }
    text
}

/// Accounts other than root that can administer the machine: members of sudo/admin/wheel,
/// users named in sudoers, and members of groups named there (`%group`). Real shell only.
pub fn admin_accounts(root: &Path) -> Vec<String> {
    let passwd = fs::read_to_string(root.join("etc/passwd")).unwrap_or_default();
    let group = fs::read_to_string(root.join("etc/group")).unwrap_or_default();
    let members = |wanted: &dyn Fn(&str) -> bool| -> Vec<String> {
        group
            .lines()
            .filter_map(|l| {
                let mut p = l.split(':');
                let name = p.next()?;
                wanted(name).then(|| p.nth(2).unwrap_or("").to_owned())
            })
            .flat_map(|m| m.split(',').map(str::to_owned).collect::<Vec<_>>())
            .filter(|m| !m.is_empty())
            .collect()
    };
    let mut sudoers = fs::read_to_string(root.join("etc/sudoers")).unwrap_or_default();
    if let Ok(entries) = fs::read_dir(root.join("etc/sudoers.d")) {
        for e in entries.flatten() {
            sudoers.push('\n');
            sudoers.push_str(&fs::read_to_string(e.path()).unwrap_or_default());
        }
    }
    let mut names: Vec<String> = members(&|n| matches!(n, "sudo" | "admin" | "wheel"));
    for line in sudoers.lines() {
        let line = line.trim();
        let first = line.split_whitespace().next().unwrap_or("");
        let is_rule = line.contains('=')
            && !line.starts_with('#')
            && ![
                "Defaults",
                "User_Alias",
                "Cmnd_Alias",
                "Host_Alias",
                "Runas_Alias",
                "@include",
                "@includedir",
            ]
            .iter()
            .any(|k| first.starts_with(k));
        if !is_rule {
            continue;
        }
        if let Some(g) = first.strip_prefix('%') {
            names.extend(members(&|n| n == g));
        } else if first != "root" {
            names.push(first.to_owned());
        }
    }
    passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let (name, uid, shell) = (f.first()?, f.get(2)?.parse::<u32>().ok()?, f.get(6)?);
            (*name != "root"
                && uid >= 1000
                && !shell.ends_with("nologin")
                && !shell.ends_with("false")
                && names.iter().any(|n| n == name))
            .then(|| name.to_string())
        })
        .collect()
}

/// Accounts with at least one key in authorized_keys.
pub fn accounts_with_keys(root: &Path) -> Vec<String> {
    let passwd = fs::read_to_string(root.join("etc/passwd")).unwrap_or_default();
    passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let (name, home) = (f.first()?, f.get(5)?);
            let keys = fs::read_to_string(
                root.join(home.trim_start_matches('/'))
                    .join(".ssh/authorized_keys"),
            )
            .ok()?;
            keys.lines()
                .any(|k| !k.trim().is_empty() && !k.trim_start().starts_with('#'))
                .then(|| name.to_string())
        })
        .collect()
}

/// Why the fix must not run now. `Ok(())` means all conditions are met.
pub fn preconditions(root: &Path, fix: &FixInfo, ssh: &dyn SshControl) -> anyhow::Result<()> {
    match fix.id {
        "ssh-root-login-off" => {
            let admins = admin_accounts(root);
            anyhow::ensure!(
                !admins.is_empty(),
                "Refused: there is no other account with sudo rights, so turning root login off could lock you out. Create an admin user first."
            );
        }
        "ssh-password-off" => {
            let with_keys = accounts_with_keys(root);
            anyhow::ensure!(
                !with_keys.is_empty(),
                "Refused: no account has an SSH key in authorized_keys. Add your public key first, then log in with it from a new session."
            );
            anyhow::ensure!(
                ssh.key_login_seen(),
                "Refused: the log shows no successful key login in the last 7 days. Open a NEW session with your SSH key first, then run this again."
            );
        }
        "auto-updates-on" => {
            anyhow::ensure!(
                root.join("usr/bin/unattended-upgrade").exists(),
                "Refused: the unattended-upgrades package is not installed. Install it first (apt install unattended-upgrades); HostTuner does not install packages."
            );
        }
        "firewall-ufw" => {
            anyhow::ensure!(
                ssh.ufw_installed(),
                "Refused: ufw is not installed. Install it first (apt install ufw); HostTuner does not install packages."
            );
            anyhow::ensure!(
                !ssh.ufw_active()?,
                "Refused: ufw is already on. HostTuner only turns it on from the off state, so it never changes rules you made."
            );
            let ports = firewall_rules(ssh)?;
            anyhow::ensure!(
                !ports.is_empty(),
                "Refused: no listening port was found, so SSH could not be allowed"
            );
        }
        _ => {}
    }
    Ok(())
}

/// Allow rules for every public listener, plus the SSH port from sshd's own settings.
pub fn firewall_rules(ssh: &dyn SshControl) -> anyhow::Result<Vec<String>> {
    let mut rules: Vec<String> = ssh
        .listening()?
        .into_iter()
        .map(|(proto, port)| format!("{port}/{proto}"))
        .collect();
    let ssh_port = ssh
        .effective()
        .ok()
        .and_then(|e| e.get("port").cloned())
        .unwrap_or_else(|| "22".into());
    anyhow::ensure!(
        ssh_port.parse::<u16>().is_ok(),
        "Refused: the SSH port could not be read"
    );
    let ssh_rule = format!("{ssh_port}/tcp");
    if !rules.contains(&ssh_rule) {
        rules.push(ssh_rule);
    }
    rules.sort();
    rules.dedup();
    Ok(rules)
}

pub fn preview(root: &Path, id: &str, ssh: &dyn SshControl) -> anyhow::Result<String> {
    let fix = info(id)?;
    if fix.kind == FixKind::Firewall {
        return preview_firewall(root, fix, ssh);
    }
    let path = if fix.kind == FixKind::AutoUpdates {
        apt_path(root)
    } else {
        dropin_path(root, id)
    };
    let mut text = format!(
        "FIX: {}\n\nWhat changes:\n  File {} (new)\n",
        fix.title,
        path.display()
    );
    for line in dropin_text(fix).lines() {
        text.push_str(&format!("    {line}\n"));
    }
    text.push_str(&format!("\nEffect: {}\nRisk: {}\n", fix.effect, fix.risk));
    if fix.kind == FixKind::AutoUpdates {
        text.push_str("\nSafety:\n  - only a file HostTuner wrote is touched; it cannot cut off access, so no timer is needed\n  - undo by hand: sudo ht fix rollback ID\n");
    } else {
        text.push_str(&format!(
        "\nSafety:\n  - sshd -t checks the configuration before it is used\n  - existing sessions stay open\n  - unless you confirm from a NEW session within {} minutes, the change is undone automatically\n  - undo by hand: sudo ht fix rollback ID\n",
        CONFIRM_WINDOW / 60
    ));
    }
    match preconditions(root, fix, ssh) {
        Ok(()) => text.push_str("\nConditions: met.\n"),
        Err(e) => text.push_str(&format!("\nConditions: NOT met. {e}\n")),
    }
    Ok(text)
}

fn preview_firewall(root: &Path, fix: &FixInfo, ssh: &dyn SshControl) -> anyhow::Result<String> {
    let mut text = format!(
        "FIX: {}\n\nWhat changes (through the ufw command only):\n",
        fix.title
    );
    text.push_str("  - default policy: deny incoming, allow outgoing\n");
    match firewall_rules(ssh) {
        Ok(rules) => {
            for r in rules {
                text.push_str(&format!("  - allow {r}\n"));
            }
        }
        Err(e) => text.push_str(&format!("  (the list of ports could not be read: {e})\n")),
    }
    text.push_str("  - ufw is switched on\n");
    text.push_str(&format!("\nEffect: {}\nRisk: {}\n", fix.effect, fix.risk));
    text.push_str(&format!(
        "\nSafety:\n  - ufw must be off now, so no rule of yours is changed\n  - SSH stays allowed, and open sessions are not cut\n  - unless you confirm from a NEW session within {} minutes, ufw is switched off and the added rules are removed\n  - undo by hand: sudo ht fix rollback ID\n  - a node's peer-to-peer ports are allowed only while the client is listening on them; start the clients first\n",
        CONFIRM_WINDOW / 60
    ));
    match preconditions(root, fix, ssh) {
        Ok(()) => text.push_str("\nConditions: met.\n"),
        Err(e) => text.push_str(&format!("\nConditions: NOT met. {e}\n")),
    }
    Ok(text)
}

pub(crate) fn save(root: &Path, j: &FixJournal) -> anyhow::Result<()> {
    let dir = journal_dir(root);
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join(format!("{}.json", j.id)),
        serde_json::to_vec_pretty(j)?,
    )?;
    Ok(())
}
pub(crate) fn load(root: &Path, id: &str) -> anyhow::Result<FixJournal> {
    anyhow::ensure!(safe_id(id), "Invalid fix ID");
    let path = journal_dir(root).join(format!("{id}.json"));
    serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("no fix record {}", path.display()))?,
    )
    .context("could not parse the fix record")
}

/// The record of this fix while it is in place.
pub fn applied(root: &Path, id: &str) -> Option<String> {
    let mut found: Vec<FixJournal> = fs::read_dir(journal_dir(root))
        .ok()?
        .flatten()
        .filter_map(|e| serde_json::from_slice(&fs::read(e.path()).ok()?).ok())
        .filter(|j: &FixJournal| j.fix == id && matches!(j.state.as_str(), "applied" | "confirmed"))
        .filter(|j| {
            root.join(j.file.trim_start_matches('/')).exists() || Path::new(&j.file).exists()
        })
        .collect();
    found.sort_by_key(|j| j.deadline_unix);
    found.pop().map(|j| j.id)
}

/// Applies one fix. `typed_ok` is true only after the person typed the consent words.
pub fn apply(
    root: &Path,
    id: &str,
    typed_ok: bool,
    ssh: &dyn SshControl,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    let fix = info(id)?;
    anyhow::ensure!(typed_ok, "Changes require explicit confirmation");
    let _lock = OperationLock::acquire(root)?;
    preconditions(root, fix, ssh)?;
    match fix.kind {
        FixKind::AutoUpdates => return apply_auto_updates(root, fix),
        FixKind::Firewall => return apply_firewall(root, fix, ssh, guard),
        FixKind::Ssh => {}
    }
    let path = dropin_path(root, id);
    let previous = match fs::read_to_string(&path) {
        Ok(old) => {
            anyhow::ensure!(
                ours(&old),
                "Refused: {} exists and was not written by HostTuner",
                path.display()
            );
            Some(old)
        }
        Err(_) => None,
    };
    ssh.validate()
        .context("The current sshd configuration is already invalid; nothing was changed")?;
    let txid = format!("{}-{}", now_unix(), std::process::id());
    let journal = FixJournal {
        id: txid.clone(),
        fix: id.into(),
        state: "applied".into(),
        deadline_unix: now_unix() + CONFIRM_WINDOW,
        file: path.display().to_string(),
        previous: previous.clone(),
        extra: Vec::new(),
    };
    save(root, &journal)?;
    guard
        .arm(&txid)
        .context("could not arm the rollback timer; nothing was changed")?;
    let undo = |reason: anyhow::Error| -> anyhow::Error {
        let restored = restore_file(&path, previous.as_deref())
            .and_then(|_| ssh.validate())
            .and_then(|_| ssh.reload());
        let _ = guard.disarm(&txid);
        let mut j = journal.clone();
        j.state = if restored.is_ok() {
            "rolled_back_after_error"
        } else {
            "rollback_failed"
        }
        .into();
        let _ = save(root, &j);
        match restored {
            Ok(()) => reason.context("The change was undone and sshd was left as it was"),
            Err(e) => reason.context(format!(
                "Undo did not finish: {e:#}. Run: sudo ht fix rollback {txid}"
            )),
        }
    };
    if let Err(e) = write_file(&path, &dropin_text(fix)) {
        return Err(undo(e));
    }
    if let Err(e) = ssh.validate() {
        return Err(undo(e));
    }
    if let Err(e) = ssh.reload() {
        return Err(undo(e));
    }
    match ssh.effective() {
        Ok(eff) => {
            for (k, v) in fix.settings {
                if eff.get(&k.to_lowercase()).map(String::as_str) != Some(*v) {
                    return Err(undo(anyhow::anyhow!(
                        "sshd still uses {k} = {} (an earlier setting wins). The fix cannot take effect here",
                        eff.get(&k.to_lowercase()).map_or("unset", String::as_str)
                    )));
                }
            }
        }
        Err(e) => return Err(undo(e)),
    }
    Ok(txid)
}

fn apply_auto_updates(root: &Path, fix: &FixInfo) -> anyhow::Result<String> {
    let path = apt_path(root);
    let previous = match fs::read_to_string(&path) {
        Ok(old) => {
            anyhow::ensure!(
                ours_apt(&old),
                "Refused: {} exists and was not written by HostTuner",
                path.display()
            );
            Some(old)
        }
        Err(_) => None,
    };
    let txid = format!("{}-{}", now_unix(), std::process::id());
    let journal = FixJournal {
        id: txid.clone(),
        fix: fix.id.into(),
        state: "confirmed".into(),
        deadline_unix: now_unix(),
        file: path.display().to_string(),
        previous: previous.clone(),
        extra: Vec::new(),
    };
    save(root, &journal)?;
    if let Err(e) = write_file(&path, &dropin_text(fix)) {
        let _ = restore_file(&path, previous.as_deref());
        let mut j = journal;
        j.state = "rolled_back_after_error".into();
        let _ = save(root, &j);
        return Err(e.context("The file could not be written; nothing was changed"));
    }
    Ok(txid)
}

fn input_policy_word(raw: &str) -> &'static str {
    match raw {
        "ACCEPT" => "allow",
        "REJECT" => "reject",
        _ => "deny",
    }
}

fn apply_firewall(
    root: &Path,
    fix: &FixInfo,
    ssh: &dyn SshControl,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    let rules = firewall_rules(ssh)?;
    let added = ssh.ufw_added()?;
    let new_rules: Vec<String> = rules
        .iter()
        .filter(|r| !added.lines().any(|l| l.trim() == format!("ufw allow {r}")))
        .cloned()
        .collect();
    let old_policy = fs::read_to_string(root.join("etc/default/ufw"))
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("DEFAULT_INPUT_POLICY="))
                .map(|v| v.trim_matches('"').to_owned())
        })
        .unwrap_or_else(|| "DROP".into());
    let mut extra = vec![format!("policy={old_policy}")];
    extra.extend(new_rules.iter().map(|r| format!("rule={r}")));
    let txid = format!("{}-{}", now_unix(), std::process::id());
    let journal = FixJournal {
        id: txid.clone(),
        fix: fix.id.into(),
        state: "applied".into(),
        deadline_unix: now_unix() + CONFIRM_WINDOW,
        file: "ufw".into(),
        previous: None,
        extra,
    };
    save(root, &journal)?;
    guard
        .arm(&txid)
        .context("could not arm the rollback timer; nothing was changed")?;
    let undo = |reason: anyhow::Error| -> anyhow::Error {
        let restored = undo_firewall(ssh, &journal.extra);
        let _ = guard.disarm(&txid);
        let mut j = journal.clone();
        j.state = if restored.is_ok() {
            "rolled_back_after_error"
        } else {
            "rollback_failed"
        }
        .into();
        let _ = save(root, &j);
        match restored {
            Ok(()) => reason.context("The change was undone and the firewall was left off"),
            Err(e) => reason.context(format!(
                "Undo did not finish: {e:#}. Run: sudo ht fix rollback {txid}"
            )),
        }
    };
    let steps = (|| -> anyhow::Result<()> {
        for r in &new_rules {
            ssh.ufw(&["allow", r])?;
        }
        ssh.ufw(&["default", "deny", "incoming"])?;
        ssh.ufw(&["default", "allow", "outgoing"])?;
        ssh.ufw(&["--force", "enable"])?;
        anyhow::ensure!(ssh.ufw_active()?, "ufw did not turn on");
        let now = ssh.ufw_added()?;
        for r in &rules {
            anyhow::ensure!(
                now.lines().any(|l| l.trim() == format!("ufw allow {r}")),
                "the rule for {r} is missing"
            );
        }
        Ok(())
    })();
    if let Err(e) = steps {
        return Err(undo(e));
    }
    Ok(txid)
}

/// Switches ufw off, removes the rules HostTuner added and restores the old incoming policy.
fn undo_firewall(ssh: &dyn SshControl, extra: &[String]) -> anyhow::Result<()> {
    let mut errors = Vec::new();
    if let Err(e) = ssh.ufw(&["disable"]) {
        errors.push(format!("disable: {e:#}"));
    }
    for r in extra.iter().filter_map(|e| e.strip_prefix("rule=")) {
        if let Err(e) = ssh.ufw(&["delete", "allow", r]) {
            errors.push(format!("delete {r}: {e:#}"));
        }
    }
    if let Some(p) = extra.iter().find_map(|e| e.strip_prefix("policy="))
        && let Err(e) = ssh.ufw(&["default", input_policy_word(p), "incoming"])
    {
        errors.push(format!("policy: {e:#}"));
    }
    anyhow::ensure!(errors.is_empty(), "{}", errors.join("; "));
    Ok(())
}

pub(crate) fn write_file(path: &Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let dir = path.parent().context("no parent directory")?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".tw-fix-{}.tmp", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)?;
    Ok(())
}

pub(crate) fn restore_file(path: &Path, previous: Option<&str>) -> anyhow::Result<()> {
    match previous {
        Some(old) => write_file(path, old),
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        },
    }
}

/// The administrator reached the server through a NEW session: keep the fix.
pub fn confirm(root: &Path, id: &str, guard: &dyn RollbackGuard) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    let mut j = load(root, id)?;
    anyhow::ensure!(
        j.state == "applied" || j.state == "confirmed",
        "The fix was already undone or not found"
    );
    if j.state == "applied" {
        anyhow::ensure!(
            now_unix() < j.deadline_unix,
            "The confirmation window has expired; the automatic undo will run"
        );
        j.state = "confirmed".into();
        save(root, &j)?;
    }
    guard.disarm(id)?;
    Ok(j.fix)
}

pub fn rollback(
    root: &Path,
    id: &str,
    ssh: &dyn SshControl,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    rollback_unlocked(root, id, ssh, guard)
}

fn rollback_unlocked(
    root: &Path,
    id: &str,
    ssh: &dyn SshControl,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    let mut j = load(root, id)?;
    anyhow::ensure!(
        matches!(
            j.state.as_str(),
            "applied" | "confirmed" | "rollback_failed"
        ),
        "The fix is not in a state that allows undo"
    );
    if j.fix == crate::totp::FIX {
        let fix = crate::totp::undo(root, &j, ssh)?;
        let _ = guard.disarm(id);
        j.state = "rolled_back".into();
        save(root, &j)?;
        return Ok(fix);
    }
    let kind = info(&j.fix)?.kind;
    if kind == FixKind::Firewall {
        undo_firewall(ssh, &j.extra)?;
        let _ = guard.disarm(id);
        j.state = "rolled_back".into();
        save(root, &j)?;
        return Ok(j.fix);
    }
    let path = PathBuf::from(&j.file);
    if kind == FixKind::AutoUpdates {
        if path.exists() {
            anyhow::ensure!(
                ours_apt(&fs::read_to_string(&path).unwrap_or_default()),
                "Refused: {} was changed by someone else",
                path.display()
            );
        }
        restore_file(&path, j.previous.as_deref())?;
        j.state = "rolled_back".into();
        save(root, &j)?;
        return Ok(j.fix);
    }
    if path.exists() {
        let current = fs::read_to_string(&path).unwrap_or_default();
        anyhow::ensure!(
            ours(&current),
            "Refused: {} was changed by someone else",
            path.display()
        );
    }
    restore_file(&path, j.previous.as_deref())?;
    ssh.validate()
        .context("sshd rejects the restored configuration")?;
    ssh.reload()?;
    let _ = guard.disarm(id);
    j.state = "rolled_back".into();
    save(root, &j)?;
    Ok(j.fix)
}

/// Called by the timer. Undoes the fix when the window passed without confirmation.
pub fn guard_tick(
    root: &Path,
    id: &str,
    ssh: &dyn SshControl,
    guard: &dyn RollbackGuard,
    now: u64,
) -> anyhow::Result<bool> {
    let _lock = OperationLock::acquire(root)?;
    let j = load(root, id)?;
    if now < j.deadline_unix || !matches!(j.state.as_str(), "applied" | "rollback_failed") {
        return Ok(false);
    }
    rollback_unlocked(root, id, ssh, guard)?;
    Ok(true)
}

pub fn render_list() -> String {
    let mut t = String::from("AVAILABLE FIXES (one at a time; preview first)\n");
    for f in &FIXES {
        t.push_str(&format!("  {:<20} {}\n", f.id, f.title));
    }
    t.push_str("\nUse: ht fix preview ID, then sudo ht fix apply ID. Unconfirmed changes are undone automatically.\n");
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Fake {
        valid: Cell<bool>,
        key_login: bool,
        effective_ok: bool,
        reloads: Cell<u32>,
        root: PathBuf,
        break_on_validate_after_write: bool,
        ufw: RefCell<Ufw>,
        fail_ufw_enable: bool,
    }
    #[derive(Default)]
    struct Ufw {
        installed: bool,
        active: bool,
        added: Vec<String>,
        policy: String,
        calls: Vec<String>,
    }
    impl Fake {
        fn new(root: &Path) -> Self {
            Fake {
                valid: Cell::new(true),
                key_login: true,
                effective_ok: true,
                reloads: Cell::new(0),
                root: root.into(),
                break_on_validate_after_write: false,
                ufw: RefCell::new(Ufw {
                    installed: true,
                    policy: "DROP".into(),
                    ..Default::default()
                }),
                fail_ufw_enable: false,
            }
        }
    }
    impl SshControl for Fake {
        fn validate(&self) -> anyhow::Result<()> {
            if self.break_on_validate_after_write
                && dropin_path(&self.root, "ssh-root-login-off").exists()
            {
                anyhow::bail!("fake: invalid config");
            }
            anyhow::ensure!(self.valid.get(), "fake: invalid config");
            Ok(())
        }
        fn reload(&self) -> anyhow::Result<()> {
            self.reloads.set(self.reloads.get() + 1);
            Ok(())
        }
        fn effective(&self) -> anyhow::Result<BTreeMap<String, String>> {
            let mut m = BTreeMap::new();
            let applied = |f: &str| dropin_path(&self.root, f).exists() && self.effective_ok;
            m.insert(
                "permitrootlogin".into(),
                if applied("ssh-root-login-off") {
                    "no"
                } else {
                    "yes"
                }
                .into(),
            );
            let pw = if applied("ssh-password-off") {
                "no"
            } else {
                "yes"
            };
            m.insert("passwordauthentication".into(), pw.into());
            m.insert("kbdinteractiveauthentication".into(), pw.into());
            Ok(m)
        }
        fn key_login_seen(&self) -> bool {
            self.key_login
        }
        fn ufw_installed(&self) -> bool {
            self.ufw.borrow().installed
        }
        fn ufw_active(&self) -> anyhow::Result<bool> {
            Ok(self.ufw.borrow().active)
        }
        fn ufw_added(&self) -> anyhow::Result<String> {
            Ok(self
                .ufw
                .borrow()
                .added
                .iter()
                .map(|r| format!("ufw allow {r}\n"))
                .collect())
        }
        fn ufw(&self, args: &[&str]) -> anyhow::Result<String> {
            let mut u = self.ufw.borrow_mut();
            u.calls.push(args.join(" "));
            match args {
                ["allow", r] => u.added.push((*r).into()),
                ["delete", "allow", r] => u.added.retain(|x| x != r),
                ["--force", "enable"] => {
                    anyhow::ensure!(!self.fail_ufw_enable, "fake: enable failed");
                    u.active = true;
                }
                ["disable"] => u.active = false,
                ["default", p, "incoming"] => u.policy = (*p).into(),
                _ => {}
            }
            Ok(String::new())
        }
        fn listening(&self) -> anyhow::Result<Vec<(String, u16)>> {
            Ok(vec![
                ("tcp".into(), 22),
                ("tcp".into(), 443),
                ("udp".into(), 30303),
            ])
        }
    }
    #[derive(Default)]
    struct Guard {
        events: RefCell<Vec<String>>,
        fail_arm: bool,
    }
    impl RollbackGuard for Guard {
        fn arm(&self, id: &str) -> anyhow::Result<()> {
            anyhow::ensure!(!self.fail_arm, "no systemd");
            self.events.borrow_mut().push(format!("arm {id}"));
            Ok(())
        }
        fn disarm(&self, id: &str) -> anyhow::Result<()> {
            self.events.borrow_mut().push(format!("disarm {id}"));
            Ok(())
        }
    }

    fn host(admin: bool, keys: bool) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("etc")).unwrap();
        fs::write(
            d.path().join("etc/passwd"),
            "root:x:0:0::/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/bash\n",
        )
        .unwrap();
        fs::write(
            d.path().join("etc/group"),
            if admin {
                "sudo:x:27:alice\n"
            } else {
                "sudo:x:27:\n"
            },
        )
        .unwrap();
        if keys {
            fs::create_dir_all(d.path().join("home/alice/.ssh")).unwrap();
            fs::write(
                d.path().join("home/alice/.ssh/authorized_keys"),
                "ssh-ed25519 AAAA test\n",
            )
            .unwrap();
        }
        d
    }

    #[test]
    fn dropin_is_small_and_marked_as_ours() {
        let t = dropin_text(info("ssh-password-off").unwrap());
        assert!(t.starts_with(HEADER));
        assert!(
            t.contains("PasswordAuthentication no")
                && t.contains("KbdInteractiveAuthentication no")
        );
    }

    #[test]
    fn root_login_fix_needs_another_admin_account() {
        let d = host(false, true);
        let ssh = Fake::new(d.path());
        let err = apply(
            d.path(),
            "ssh-root-login-off",
            true,
            &ssh,
            &Guard::default(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("no other account with sudo"));
        assert!(!dropin_path(d.path(), "ssh-root-login-off").exists());
        let d = host(true, true);
        let ssh = Fake::new(d.path());
        assert!(
            apply(
                d.path(),
                "ssh-root-login-off",
                true,
                &ssh,
                &Guard::default()
            )
            .is_ok()
        );
    }

    #[test]
    fn admins_are_found_through_sudoers_files_and_groups() {
        let d = host(false, true);
        fs::create_dir_all(d.path().join("etc/sudoers.d")).unwrap();
        fs::write(
            d.path().join("etc/sudoers.d/90-cloud-init-users"),
            "# User rules\nalice ALL=(ALL) NOPASSWD:ALL\n",
        )
        .unwrap();
        assert_eq!(admin_accounts(d.path()), vec!["alice".to_string()]);
        let d = host(false, true);
        fs::write(
            d.path().join("etc/sudoers"),
            "Defaults env_reset\nroot ALL=(ALL:ALL) ALL\n%ops ALL=(ALL) ALL\n",
        )
        .unwrap();
        assert!(admin_accounts(d.path()).is_empty());
        fs::write(d.path().join("etc/group"), "ops:x:1001:alice\n").unwrap();
        assert_eq!(admin_accounts(d.path()), vec!["alice".to_string()]);
    }

    #[test]
    fn password_off_needs_a_key_and_a_seen_key_login() {
        let d = host(true, false);
        let ssh = Fake::new(d.path());
        let e = apply(d.path(), "ssh-password-off", true, &ssh, &Guard::default()).unwrap_err();
        assert!(e.to_string().contains("no account has an SSH key"));
        let d = host(true, true);
        let mut ssh = Fake::new(d.path());
        ssh.key_login = false;
        let e = apply(d.path(), "ssh-password-off", true, &ssh, &Guard::default()).unwrap_err();
        assert!(e.to_string().contains("no successful key login"));
        assert!(
            !dropin_path(d.path(), "ssh-password-off").exists(),
            "nothing written"
        );
        assert!(
            preview(d.path(), "ssh-password-off", &ssh)
                .unwrap()
                .contains("NOT met")
        );
    }

    #[test]
    fn apply_without_typed_consent_changes_nothing() {
        let d = host(true, true);
        let ssh = Fake::new(d.path());
        assert!(apply(d.path(), "ssh-password-off", false, &ssh, &Guard::default()).is_err());
        assert!(!dropin_path(d.path(), "ssh-password-off").exists());
    }

    #[test]
    fn apply_arms_timer_confirm_disarms_and_rollback_restores() {
        let d = host(true, true);
        let ssh = Fake::new(d.path());
        let guard = Guard::default();
        let id = apply(d.path(), "ssh-password-off", true, &ssh, &guard).unwrap();
        assert!(dropin_path(d.path(), "ssh-password-off").exists());
        assert_eq!(guard.events.borrow()[0], format!("arm {id}"));
        assert_eq!(ssh.reloads.get(), 1);
        assert_eq!(confirm(d.path(), &id, &guard).unwrap(), "ssh-password-off");
        assert_eq!(
            guard.events.borrow().last().unwrap(),
            &format!("disarm {id}")
        );
        rollback(d.path(), &id, &ssh, &guard).unwrap();
        assert!(!dropin_path(d.path(), "ssh-password-off").exists());
        assert!(
            rollback(d.path(), &id, &ssh, &guard).is_err(),
            "second undo is refused"
        );
    }

    #[test]
    fn unconfirmed_fix_is_undone_by_the_timer_only_after_the_deadline() {
        let d = host(true, true);
        let ssh = Fake::new(d.path());
        let guard = Guard::default();
        let id = apply(d.path(), "ssh-root-login-off", true, &ssh, &guard).unwrap();
        let deadline = load(d.path(), &id).unwrap().deadline_unix;
        assert!(!guard_tick(d.path(), &id, &ssh, &guard, deadline - 1).unwrap());
        assert!(dropin_path(d.path(), "ssh-root-login-off").exists());
        assert!(guard_tick(d.path(), &id, &ssh, &guard, deadline).unwrap());
        assert!(!dropin_path(d.path(), "ssh-root-login-off").exists());
        assert_eq!(load(d.path(), &id).unwrap().state, "rolled_back");
    }

    #[test]
    fn confirmed_fix_is_not_undone_by_the_timer_and_late_confirm_is_refused() {
        let d = host(true, true);
        let ssh = Fake::new(d.path());
        let guard = Guard::default();
        let id = apply(d.path(), "ssh-root-login-off", true, &ssh, &guard).unwrap();
        confirm(d.path(), &id, &guard).unwrap();
        assert!(!guard_tick(d.path(), &id, &ssh, &guard, u64::MAX).unwrap());
        let id2 = apply(d.path(), "ssh-password-off", true, &ssh, &guard).unwrap();
        let mut j = load(d.path(), &id2).unwrap();
        j.deadline_unix = 1;
        save(d.path(), &j).unwrap();
        assert!(confirm(d.path(), &id2, &guard).is_err());
    }

    #[test]
    fn invalid_config_after_write_is_undone_and_sshd_is_not_reloaded() {
        let d = host(true, true);
        let mut ssh = Fake::new(d.path());
        ssh.break_on_validate_after_write = true;
        let guard = Guard::default();
        let e = apply(d.path(), "ssh-root-login-off", true, &ssh, &guard).unwrap_err();
        assert!(format!("{e:#}").contains("undone"));
        assert!(!dropin_path(d.path(), "ssh-root-login-off").exists());
        assert_eq!(ssh.reloads.get(), 1, "only the reload after undo");
        assert!(
            guard
                .events
                .borrow()
                .iter()
                .any(|e| e.starts_with("disarm"))
        );
    }

    #[test]
    fn a_setting_that_does_not_take_effect_is_undone() {
        let d = host(true, true);
        let mut ssh = Fake::new(d.path());
        ssh.effective_ok = false;
        let e = apply(
            d.path(),
            "ssh-root-login-off",
            true,
            &ssh,
            &Guard::default(),
        )
        .unwrap_err();
        assert!(format!("{e:#}").contains("an earlier setting wins"));
        assert!(!dropin_path(d.path(), "ssh-root-login-off").exists());
    }

    #[test]
    fn foreign_file_at_our_path_is_never_overwritten_or_removed() {
        let d = host(true, true);
        let ssh = Fake::new(d.path());
        let path = dropin_path(d.path(), "ssh-root-login-off");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "PermitRootLogin yes\n").unwrap();
        assert!(
            apply(
                d.path(),
                "ssh-root-login-off",
                true,
                &ssh,
                &Guard::default()
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "PermitRootLogin yes\n");
    }

    #[test]
    fn timer_that_cannot_be_armed_blocks_the_change() {
        let d = host(true, true);
        let ssh = Fake::new(d.path());
        let guard = Guard {
            fail_arm: true,
            ..Guard::default()
        };
        assert!(apply(d.path(), "ssh-root-login-off", true, &ssh, &guard).is_err());
        assert!(!dropin_path(d.path(), "ssh-root-login-off").exists());
    }

    #[test]
    fn log_and_effective_parsers() {
        assert!(has_key_login(
            "Accepted publickey for alice from 10.0.0.1 port 5 ssh2: ED25519 SHA256:x"
        ));
        assert!(!has_key_login("Accepted password for alice from 10.0.0.1"));
        assert_eq!(
            parse_effective("PermitRootLogin no\npasswordauthentication yes\n")["permitrootlogin"],
            "no"
        );
        assert!(info("nope").is_err());
        assert!(!safe_id("../x"));
    }

    #[test]
    fn ss_output_keeps_only_public_listeners() {
        let text = "tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:*\ntcp LISTEN 0 4096 127.0.0.1:8545 0.0.0.0:*\ntcp LISTEN 0 128 [::]:22 [::]:*\nudp UNCONN 0 0 *:30303 *:*\nudp UNCONN 0 0 127.0.0.53%lo:53 0.0.0.0:*\ntcp LISTEN 0 1 [::1]:631 [::]:*\n";
        assert_eq!(
            parse_ss(text),
            vec![("tcp".to_owned(), 22), ("udp".to_owned(), 30303)]
        );
    }

    #[test]
    fn firewall_fix_allows_listeners_and_ssh_then_undoes_everything() {
        let d = host(true, true);
        fs::create_dir_all(d.path().join("etc/default")).unwrap();
        fs::write(
            d.path().join("etc/default/ufw"),
            "DEFAULT_INPUT_POLICY=\"ACCEPT\"\n",
        )
        .unwrap();
        let fake = Fake::new(d.path());
        fake.ufw.borrow_mut().added.push("443/tcp".into()); // the administrator's own rule
        let guard = Guard::default();
        let tx = apply(d.path(), "firewall-ufw", true, &fake, &guard).unwrap();
        {
            let u = fake.ufw.borrow();
            assert!(u.active);
            assert!(
                u.added.contains(&"22/tcp".to_owned()) && u.added.contains(&"30303/udp".to_owned())
            );
            assert_eq!(u.policy, "deny");
        }
        assert!(guard.events.borrow().iter().any(|e| e.starts_with("arm ")));
        rollback(d.path(), &tx, &fake, &guard).unwrap();
        let u = fake.ufw.borrow();
        assert!(!u.active);
        assert_eq!(
            u.added,
            vec!["443/tcp".to_owned()],
            "only rules HostTuner added are removed"
        );
        assert_eq!(u.policy, "allow", "the old policy ACCEPT is restored");
    }

    #[test]
    fn firewall_fix_refuses_when_ufw_is_on_or_missing_and_undoes_a_failed_enable() {
        let d = host(true, true);
        let mut fake = Fake::new(d.path());
        fake.ufw.borrow_mut().active = true;
        assert!(apply(d.path(), "firewall-ufw", true, &fake, &Guard::default()).is_err());
        fake.ufw.borrow_mut().active = false;
        fake.ufw.borrow_mut().installed = false;
        assert!(apply(d.path(), "firewall-ufw", true, &fake, &Guard::default()).is_err());
        fake.ufw.borrow_mut().installed = true;
        fake.fail_ufw_enable = true;
        let err = apply(d.path(), "firewall-ufw", true, &fake, &Guard::default()).unwrap_err();
        assert!(format!("{err:#}").contains("undone"));
        let u = fake.ufw.borrow();
        assert!(!u.active && u.added.is_empty());
    }

    #[test]
    fn firewall_timer_switches_ufw_off_when_nobody_confirms() {
        let d = host(true, true);
        let fake = Fake::new(d.path());
        let guard = Guard::default();
        let tx = apply(d.path(), "firewall-ufw", true, &fake, &guard).unwrap();
        assert!(!guard_tick(d.path(), &tx, &fake, &guard, now_unix() + 1).unwrap());
        assert!(
            guard_tick(
                d.path(),
                &tx,
                &fake,
                &guard,
                now_unix() + CONFIRM_WINDOW + 1
            )
            .unwrap()
        );
        assert!(!fake.ufw.borrow().active);
    }

    #[test]
    fn auto_updates_fix_needs_the_package_and_only_touches_its_own_file() {
        let d = host(true, true);
        let fake = Fake::new(d.path());
        assert!(apply(d.path(), "auto-updates-on", true, &fake, &Guard::default()).is_err());
        let bin = d.path().join("usr/bin/unattended-upgrade");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, "").unwrap();
        let tx = apply(d.path(), "auto-updates-on", true, &fake, &Guard::default()).unwrap();
        let text = fs::read_to_string(apt_path(d.path())).unwrap();
        assert!(text.contains("APT::Periodic::Unattended-Upgrade \"1\";"));
        rollback(d.path(), &tx, &fake, &Guard::default()).unwrap();
        assert!(!apt_path(d.path()).exists());
        fs::create_dir_all(apt_path(d.path()).parent().unwrap()).unwrap();
        fs::write(apt_path(d.path()), "// mine\n").unwrap();
        assert!(apply(d.path(), "auto-updates-on", true, &fake, &Guard::default()).is_err());
    }
}
