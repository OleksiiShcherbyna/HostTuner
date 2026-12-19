//! Read-only security audit: SSH, firewall, updates, permissions, open ports and services.
//! Nothing here changes the system. Fixes live in `fixes.rs` and are applied one at a time.
use crate::HostScan;
use std::{collections::BTreeMap, path::Path};

#[derive(serde::Serialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Ok,
    Info,
    Warn,
    Problem,
}

#[derive(serde::Serialize, Debug, Clone, PartialEq, Eq)]
pub struct AuditItem {
    /// What kind of finding this is; one of `IDS`. Interfaces translate by it.
    pub id: &'static str,
    /// The variable parts of `text`, in the order they are named for this ID.
    pub values: Vec<String>,
    pub area: &'static str,
    pub severity: Severity,
    pub text: String,
    /// ID for `ht fix preview <id>`. `None` means advice only.
    pub fix: Option<&'static str>,
}

pub const IDS: [&str; 28] = [
    "secrets-readable",
    "ubuntu-pro",
    "cpu-mitigations-off",
    "platform-unsupported",
    "sshd-unreadable",
    "ssh-root-password",
    "ssh-root-off",
    "ssh-root-keys",
    "ssh-root-default",
    "ssh-password-on",
    "ssh-password-off",
    "ssh-empty-passwords",
    "ssh-pubkey-off",
    "ssh-x11",
    "ssh-max-auth",
    "firewall-unknown",
    "firewall-off",
    "firewall-on",
    "auto-updates-on",
    "auto-updates-off",
    "security-updates-none",
    "security-updates-waiting",
    "reboot-required",
    "file-mode",
    "file-owner",
    "port-risky",
    "port-open",
    "service-risky",
];

/// Facts collected from files and fixed commands. Tests build this by hand.
#[derive(Debug, Clone, Default)]
pub struct SystemFacts {
    /// Effective sshd settings, lowercase keys. `None` if sshd settings could not be read.
    pub sshd: Option<BTreeMap<String, String>>,
    pub unattended_upgrades: Option<bool>,
    pub security_updates: Option<usize>,
    pub reboot_required: bool,
    /// Ubuntu Pro: (attached, Livepatch on). `None` where `pro` is not installed.
    pub pro: Option<(bool, bool)>,
    /// Files that look like they hold a secret and that every user can read.
    pub readable_secrets: Vec<String>,
    /// (path, mode, owner uid) for sensitive files that exist.
    pub files: Vec<(String, u32, u32)>,
}

/// First occurrence wins, like sshd. `Match` blocks are ignored (they are conditional).
pub fn parse_sshd_config(text: &str, into: &mut BTreeMap<String, String>) {
    let mut in_match = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or("").to_lowercase();
        let value = parts
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .to_lowercase();
        if key == "match" {
            in_match = true;
            continue;
        }
        if !in_match && !key.is_empty() {
            into.entry(key).or_insert(value);
        }
    }
}

/// Reads sshd_config and sshd_config.d under `root`, in the order sshd reads them
/// (the main file includes the drop-ins first on Ubuntu 24.04 and Debian 13).
pub fn read_sshd_files(root: &Path) -> Option<BTreeMap<String, String>> {
    let main = std::fs::read_to_string(root.join("etc/ssh/sshd_config")).ok()?;
    let mut map = BTreeMap::new();
    let mut dropins: Vec<_> = std::fs::read_dir(root.join("etc/ssh/sshd_config.d"))
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    dropins.retain(|p| p.extension().is_some_and(|e| e == "conf"));
    dropins.sort();
    let include_first = main
        .lines()
        .position(|l| l.trim_start().to_lowercase().starts_with("include"));
    let first_setting = main
        .lines()
        .position(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    let dropins_first = include_first.is_some() && include_first == first_setting;
    let read_all = |map: &mut BTreeMap<String, String>| {
        for p in &dropins {
            if let Ok(t) = std::fs::read_to_string(p) {
                parse_sshd_config(&t, map);
            }
        }
    };
    if dropins_first {
        read_all(&mut map);
    }
    parse_sshd_config(&main, &mut map);
    if !dropins_first {
        read_all(&mut map);
    }
    Some(map)
}

pub fn gather(root: &Path) -> SystemFacts {
    gather_with(root, &mut |_| {})
}

/// Phases reported to `phase`, in order: ssh, updates, auto-updates, permissions.
pub const GATHER_PHASES: [&str; 4] = ["ssh", "updates", "auto-updates", "permissions"];

pub fn gather_with(root: &Path, phase: &mut dyn FnMut(&'static str)) -> SystemFacts {
    gather_counted(root, phase, &mut || {
        crate::updates::available()
            .ok()
            .map(|list| security_count(&list))
    })
}

/// Names of files that look like they hold a secret (`.env`, Compose files, private keys,
/// `wp-config.php`) and that any user can read. Only the names are taken, never the contents.
pub fn find_readable_secrets(root: &Path) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let mut found = Vec::new();
    let mut visited = 0usize;
    let mut stack: Vec<(std::path::PathBuf, u8)> = ["srv", "opt", "var/www", "root", "home"]
        .iter()
        .map(|d| (root.join(d), 0))
        .collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 20_000 || found.len() >= 20 {
                return found;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                let skip = matches!(name.as_str(), "node_modules" | ".git" | "target" | ".cache");
                if depth < 4 && !skip && !entry.file_type().is_ok_and(|t| t.is_symlink()) {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let secret_name = name == ".env"
                || name.ends_with(".env")
                || name.starts_with("docker-compose")
                || name == "wp-config.php"
                || matches!(name.as_str(), "id_rsa" | "id_ed25519" | "id_ecdsa");
            // A Compose file is only a finding when it carries something that looks secret.
            let holds_secret = || {
                !name.starts_with("docker-compose")
                    || std::fs::read_to_string(&path).is_ok_and(|t| {
                        let t = t.to_lowercase();
                        ["password", "secret", "token", "api_key", "apikey"]
                            .iter()
                            .any(|w| t.contains(w))
                    })
            };
            if secret_name && meta.permissions().mode() & 0o004 != 0 && holds_secret() {
                found.push(path.to_string_lossy().into_owned());
            }
        }
    }
    found
}

/// `pro status --format json`: whether the machine is attached, and Livepatch is on.
pub fn parse_pro(text: &str) -> Option<(bool, bool)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let attached = v["attached"].as_bool()?;
    let livepatch = v["services"].as_array().is_some_and(|list| {
        list.iter()
            .any(|s| s["name"] == "livepatch" && s["status"] == "enabled")
    });
    Some((attached, livepatch))
}

/// The security updates among the waiting ones.
pub fn security_count(list: &[crate::updates::Package]) -> usize {
    list.iter().filter(|p| p.security).count()
}

/// Like `gather_with`; `security_updates` is asked for the count, so that a caller that has
/// the list already does not fetch it twice.
pub fn gather_counted(
    root: &Path,
    phase: &mut dyn FnMut(&'static str),
    security_updates: &mut dyn FnMut() -> Option<usize>,
) -> SystemFacts {
    use std::os::unix::fs::MetadataExt;
    phase("ssh");
    let mut facts = SystemFacts {
        sshd: read_sshd_files(root),
        reboot_required: root.join("var/run/reboot-required").exists(),
        ..SystemFacts::default()
    };
    if root == Path::new("/") {
        // `sshd -T` prints the effective configuration; it needs root.
        if let Some(text) = crate::scan::fixed_command("/usr/sbin/sshd", &["-T"]) {
            let mut map = BTreeMap::new();
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(' ') {
                    map.entry(k.to_lowercase())
                        .or_insert(v.trim().to_lowercase());
                }
            }
            if !map.is_empty() {
                facts.sshd = Some(map);
            }
        }
        facts.readable_secrets = find_readable_secrets(root);
        facts.pro = crate::scan::fixed_command("/usr/bin/pro", &["status", "--format", "json"])
            .and_then(|t| parse_pro(&t));
        phase("updates");
        // `apt list`, not a simulated upgrade: with hundreds of updates that takes a minute.
        facts.security_updates = security_updates();
    }
    phase("auto-updates");
    facts.unattended_upgrades =
        std::fs::read_to_string(root.join("etc/apt/apt.conf.d/20auto-upgrades"))
            .ok()
            .map(|t| {
                t.lines().any(|l| {
                    l.contains("Unattended-Upgrade")
                        && l.contains("\"1\"")
                        && !l.trim_start().starts_with("//")
                })
            });
    phase("permissions");
    for path in [
        "etc/shadow",
        "etc/passwd",
        "etc/sudoers",
        "etc/ssh/sshd_config",
        "root",
    ] {
        if let Ok(meta) = std::fs::metadata(root.join(path)) {
            facts
                .files
                .push((format!("/{path}"), meta.mode() & 0o7777, meta.uid()));
        }
    }
    facts
}

const RISKY_PORTS: [(u16, &str); 6] = [
    (23, "telnet"),
    (21, "FTP"),
    (3306, "MySQL"),
    (5432, "PostgreSQL"),
    (6379, "Redis"),
    (27017, "MongoDB"),
];
const RISKY_SERVICES: [&str; 5] = ["telnet", "rsh", "rlogin", "vsftpd", "tftpd"];

fn is_loopback(address: &str) -> bool {
    address.starts_with("127.") || address == "::1"
}

pub fn audit(scan: &HostScan, facts: &SystemFacts) -> Vec<AuditItem> {
    use Severity::*;
    let mut out = Vec::new();
    let mut add = |id, area, severity, text: String, fix, values: Vec<String>| {
        out.push(AuditItem {
            id,
            values,
            area,
            severity,
            text,
            fix,
        })
    };
    // Platform and CPU protection (kept from the first version).
    if scan
        .cpu_mitigations
        .as_deref()
        .is_some_and(|s| s.contains("mitigations=off"))
    {
        add("cpu-mitigations-off", "cpu", Problem, "Parameter mitigations=off: CPU vulnerability protection is disabled. HostTuner never disables it.".into(), None, Vec::new());
    }
    if !scan.supported_platform {
        add("platform-unsupported", "platform", Warn, "The OS or architecture is outside the tested support list; settings cannot be applied.".into(), None, Vec::new());
    }
    // SSH
    match &facts.sshd {
        None => add(
            "sshd-unreadable",
            "ssh",
            Info,
            "No SSH server configuration was found (sshd not installed, or not readable).".into(),
            None,
            Vec::new(),
        ),
        Some(ssh) => {
            let get = |k: &str| ssh.get(k).map(String::as_str);
            match get("permitrootlogin") {
                Some("yes") => add(
                    "ssh-root-password",
                    "ssh",
                    Problem,
                    "Root can log in over SSH with a password (PermitRootLogin yes).".into(),
                    Some("ssh-root-login-off"),
                    Vec::new(),
                ),
                Some("no") => add(
                    "ssh-root-off",
                    "ssh",
                    Ok,
                    "Root login over SSH is off.".into(),
                    None,
                    Vec::new(),
                ),
                Some(other) => add(
                    "ssh-root-keys",
                    "ssh",
                    Ok,
                    format!("Root login over SSH: {other} (keys only)."),
                    None,
                    vec![other.to_owned()],
                ),
                None => add(
                    "ssh-root-default",
                    "ssh",
                    Info,
                    "PermitRootLogin is not set; the OpenSSH default applies (keys only).".into(),
                    None,
                    Vec::new(),
                ),
            }
            if get("passwordauthentication").unwrap_or("yes") == "yes" {
                add("ssh-password-on", "ssh", Warn, "Password login over SSH is on. Keys are safer, but only turn passwords off after a key login is verified in a new session.".into(), Some("ssh-password-off"), Vec::new());
            } else {
                add(
                    "ssh-password-off",
                    "ssh",
                    Ok,
                    "Password login over SSH is off.".into(),
                    None,
                    Vec::new(),
                );
            }
            if get("permitemptypasswords") == Some("yes") {
                add("ssh-empty-passwords", "ssh", Problem, "Accounts with empty passwords may log in over SSH (PermitEmptyPasswords yes). Fix this in sshd_config by hand.".into(), None, Vec::new());
            }
            if get("pubkeyauthentication") == Some("no") {
                add(
                    "ssh-pubkey-off",
                    "ssh",
                    Warn,
                    "Key login over SSH is disabled.".into(),
                    None,
                    Vec::new(),
                );
            }
            if get("x11forwarding") == Some("yes") {
                add(
                    "ssh-x11",
                    "ssh",
                    Info,
                    "X11 forwarding is on. Turn it off if you do not need it.".into(),
                    None,
                    Vec::new(),
                );
            }
            if get("maxauthtries")
                .and_then(|v| v.parse::<u32>().ok())
                .is_some_and(|n| n > 6)
            {
                add(
                    "ssh-max-auth",
                    "ssh",
                    Info,
                    "MaxAuthTries is above 6.".into(),
                    None,
                    Vec::new(),
                );
            }
        }
    }
    // Firewall
    match scan.firewall.as_deref() {
        None => add("firewall-unknown", "firewall", Warn, "The firewall state could not be determined; check it by hand.".into(), None, Vec::new()),
        Some(s) if s.to_lowercase().contains("inactive") || s.contains("no rules found") => add("firewall-off", 
            "firewall", Warn,
            "The firewall is off or has no active rules. `ht fix preview firewall-ufw` shows a plan that keeps SSH and every port that listens now open.".into(), Some("firewall-ufw"), Vec::new()),
        Some(_) => add("firewall-on", "firewall", Ok, "A firewall with rules is active.".into(), None, Vec::new()),
    }
    // Updates
    match facts.unattended_upgrades {
        Some(true) => add(
            "auto-updates-on",
            "updates",
            Ok,
            "Automatic security updates are enabled.".into(),
            None,
            Vec::new(),
        ),
        Some(false) | None => add(
            "auto-updates-off",
            "updates",
            Warn,
            "Automatic security updates are not enabled (unattended-upgrades).".into(),
            Some("auto-updates-on"),
            Vec::new(),
        ),
    }
    match facts.security_updates {
        Some(0) => add(
            "security-updates-none",
            "updates",
            Ok,
            "No pending security updates.".into(),
            None,
            Vec::new(),
        ),
        Some(n) => add(
            "security-updates-waiting",
            "updates",
            Warn,
            format!("{n} security update(s) are waiting. Install them with apt."),
            None,
            vec![n.to_string()],
        ),
        None => {}
    }
    if facts.reboot_required {
        add(
            "reboot-required",
            "updates",
            Warn,
            "A reboot is required to finish updates.".into(),
            None,
            Vec::new(),
        );
    }
    match facts.pro {
        Some((false, _)) => add(
            "ubuntu-pro",
            "updates",
            Info,
            "Ubuntu Pro is not attached: no extended security updates and no Livepatch (kernel fixes without a reboot). It is free for personal use on up to five machines.".into(),
            None,
            Vec::new(),
        ),
        Some((true, false)) => add(
            "ubuntu-pro",
            "updates",
            Info,
            "Ubuntu Pro is attached but Livepatch is off: kernel security fixes wait for a reboot.".into(),
            None,
            Vec::new(),
        ),
        _ => {}
    }
    if !facts.readable_secrets.is_empty() {
        add(
            "secrets-readable",
            "permissions",
            Warn,
            format!(
                "{} file(s) that may hold passwords or keys can be read by every user: {}. Make them readable by their owner only (chmod 600).",
                facts.readable_secrets.len(),
                facts.readable_secrets.join(", ")
            ),
            None,
            vec![
                facts.readable_secrets.len().to_string(),
                facts.readable_secrets.join(", "),
            ],
        );
    }
    // Permissions
    for (path, mode, uid) in &facts.files {
        let world_writable = mode & 0o002 != 0;
        let shadow_open = path == "/etc/shadow" && mode & 0o007 != 0;
        if world_writable || shadow_open {
            add(
                "file-mode",
                "permissions",
                Problem,
                format!("{path} has mode {mode:04o}, which lets other users change or read it."),
                None,
                vec![path.clone(), format!("{mode:04o}")],
            );
        } else if *uid != 0 {
            add(
                "file-owner",
                "permissions",
                Warn,
                format!("{path} is not owned by root (uid {uid})."),
                None,
                vec![path.clone(), uid.to_string()],
            );
        }
    }
    // Open ports: the risky ones one by one, the rest in a single line.
    let mut seen = std::collections::BTreeSet::new();
    let mut plain: Vec<String> = Vec::new();
    for l in scan
        .listener_queues
        .iter()
        .filter(|l| !is_loopback(&l.address))
    {
        if !seen.insert((l.port, l.process.clone())) {
            continue;
        }
        let who = l.process.as_deref().unwrap_or("unknown process");
        if let Some((_, name)) = RISKY_PORTS.iter().find(|(p, _)| *p == l.port) {
            add(
                "port-risky",
                "ports",
                Warn,
                format!(
                    "{name} (port {}) listens on all addresses ({who}). Bind it to localhost or firewall it unless clients need it.",
                    l.port
                ),
                None,
                vec![(*name).to_owned(), l.port.to_string(), who.to_owned()],
            );
        } else {
            plain.push(match &l.process {
                Some(name) => format!("{} ({name})", l.port),
                None => l.port.to_string(),
            });
        }
    }
    if !plain.is_empty() {
        let list = plain.join(", ");
        let unknown = plain.iter().all(|p| !p.contains('('));
        add(
            "port-open",
            "ports",
            Info,
            format!(
                "{} port(s) are open to the network: {list}.{}",
                plain.len(),
                if unknown {
                    " Process names are visible only as root."
                } else {
                    ""
                }
            ),
            None,
            vec![plain.len().to_string(), list],
        );
    }
    // Services
    if let Some(services) = &scan.services {
        for s in services {
            if RISKY_SERVICES.iter().any(|r| s.starts_with(r)) {
                add(
                    "service-risky",
                    "services",
                    Warn,
                    format!(
                        "The service {s} is running; it sends data in clear text or is rarely needed."
                    ),
                    None,
                    vec![s.clone()],
                );
            }
        }
    }
    out
}

/// One number from 0 to 100 for "how well is this server closed": every problem costs 12,
/// every warning 5, and the score never goes below 0. Information and good findings cost nothing.
/// It is a way to see change between two checks, not a certificate.
pub fn score(items: &[AuditItem]) -> u8 {
    let cost: u32 = items
        .iter()
        .map(|i| match i.severity {
            Severity::Problem => 12,
            Severity::Warn => 5,
            _ => 0,
        })
        .sum();
    100u32.saturating_sub(cost) as u8
}

/// Legacy plain-text list of problems (used by the wizard check step).
pub fn findings(scan: &HostScan) -> Vec<String> {
    audit(scan, &SystemFacts::default())
        .into_iter()
        .filter(|i| {
            i.severity >= Severity::Warn && matches!(i.area, "cpu" | "platform" | "firewall")
        })
        .map(|i| i.text)
        .collect()
}

pub fn render(items: &[AuditItem]) -> String {
    let mut text = String::from("SECURITY AUDIT (read-only)\n");
    for item in items {
        let tag = match item.severity {
            Severity::Ok => "ok     ",
            Severity::Info => "info   ",
            Severity::Warn => "WARNING",
            Severity::Problem => "PROBLEM",
        };
        text.push_str(&format!("[{tag}] {}: {}", item.area, item.text));
        if let Some(fix) = item.fix {
            text.push_str(&format!("  -> ht fix preview {fix}"));
        }
        text.push('\n');
    }
    let (problems, warnings) = (
        items
            .iter()
            .filter(|i| i.severity == Severity::Problem)
            .count(),
        items
            .iter()
            .filter(|i| i.severity == Severity::Warn)
            .count(),
    );
    text.push_str(&format!(
        "\nSummary: {problems} problem(s), {warnings} warning(s). Score: {}/100.\n",
        score(items)
    ));
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn readable_secret_files_are_found_by_name_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("tw-secrets-{}", std::process::id()));
        let app = dir.join("srv/app");
        std::fs::create_dir_all(&app).unwrap();
        for (name, mode) in [
            (".env", 0o644),
            ("docker-compose.yml", 0o600),
            ("notes.txt", 0o644),
        ] {
            let f = app.join(name);
            std::fs::write(&f, "PASSWORD=x").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let found = super::find_readable_secrets(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("srv/app/.env"));
    }

    #[test]
    fn pro_status_is_read_from_json() {
        let on = r#"{"attached": true, "services": [{"name": "livepatch", "status": "enabled"}]}"#;
        assert_eq!(super::parse_pro(on), Some((true, true)));
        assert_eq!(
            super::parse_pro(r#"{"attached": false, "services": []}"#),
            Some((false, false))
        );
        assert_eq!(super::parse_pro("not json"), None);
    }

    #[test]
    fn the_score_falls_with_problems_and_warnings_and_stops_at_zero() {
        let item = |severity| super::AuditItem {
            id: "port-open",
            values: vec![],
            area: "ports",
            severity,
            text: String::new(),
            fix: None,
        };
        use super::Severity::*;
        assert_eq!(super::score(&[]), 100);
        assert_eq!(super::score(&[item(Ok), item(Info)]), 100);
        assert_eq!(super::score(&[item(Problem), item(Warn)]), 83);
        assert_eq!(super::score(&vec![item(Problem); 20]), 0);
    }
    use super::*;

    fn ssh(pairs: &[(&str, &str)]) -> SystemFacts {
        SystemFacts {
            sshd: Some(
                pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            ),
            ..SystemFacts::default()
        }
    }

    #[test]
    fn first_value_wins_and_match_blocks_are_ignored() {
        let mut map = BTreeMap::new();
        parse_sshd_config(
            "PasswordAuthentication no\nPasswordAuthentication yes\nMatch User bob\n  PermitRootLogin yes\n",
            &mut map,
        );
        assert_eq!(map["passwordauthentication"], "no");
        assert!(!map.contains_key("permitrootlogin"));
    }

    #[test]
    fn dropins_before_include_line_override_the_main_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("etc/ssh/sshd_config.d")).unwrap();
        std::fs::write(
            dir.path().join("etc/ssh/sshd_config"),
            "Include /etc/ssh/sshd_config.d/*.conf\nPasswordAuthentication yes\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("etc/ssh/sshd_config.d/90-test.conf"),
            "PasswordAuthentication no\n",
        )
        .unwrap();
        let map = read_sshd_files(dir.path()).unwrap();
        assert_eq!(map["passwordauthentication"], "no");
    }

    #[test]
    fn ssh_findings_offer_fixes_only_where_a_fix_exists() {
        let scan = HostScan::default();
        let items = audit(
            &scan,
            &ssh(&[
                ("permitrootlogin", "yes"),
                ("passwordauthentication", "yes"),
                ("permitemptypasswords", "yes"),
            ]),
        );
        let fix_ids: Vec<_> = items.iter().filter_map(|i| i.fix).collect();
        assert!(fix_ids.contains(&"ssh-root-login-off") && fix_ids.contains(&"ssh-password-off"));
        let empty = items
            .iter()
            .find(|i| i.text.contains("empty passwords"))
            .unwrap();
        assert_eq!(empty.fix, None, "no automatic fix for empty passwords");
        assert_eq!(empty.severity, Severity::Problem);
        let good = audit(
            &scan,
            &ssh(&[("permitrootlogin", "no"), ("passwordauthentication", "no")]),
        );
        assert!(
            good.iter()
                .filter(|i| i.area == "ssh")
                .all(|i| i.fix.is_none() && i.severity <= Severity::Warn)
        );
    }

    #[test]
    fn exposed_database_ports_and_clear_text_services_are_flagged_but_loopback_is_not() {
        let mut scan = HostScan {
            services: Some(vec!["vsftpd.service".into(), "nginx.service".into()]),
            ..HostScan::default()
        };
        let mk = |addr: &str, port, name: &str| crate::scan::ListenerQueue {
            address: addr.into(),
            port,
            queued: 0,
            backlog_limit: 128,
            process: Some(name.into()),
            pid: Some(1),
        };
        scan.listener_queues = vec![
            mk("0.0.0.0", 5432, "postgres"),
            mk("127.0.0.1", 6379, "redis-server"),
            mk("0.0.0.0", 443, "nginx"),
        ];
        let items = audit(&scan, &SystemFacts::default());
        assert!(items.iter().any(|i| i.area == "ports"
            && i.severity == Severity::Warn
            && i.text.contains("PostgreSQL")));
        assert!(!items.iter().any(|i| i.text.contains("Redis")));
        assert!(
            items.iter().any(|i| i.area == "ports"
                && i.severity == Severity::Info
                && i.text.contains("443"))
        );
        assert!(
            items
                .iter()
                .any(|i| i.area == "services" && i.text.contains("vsftpd"))
        );
    }

    #[test]
    fn permission_problems_and_update_state_are_reported() {
        let facts = SystemFacts {
            files: vec![
                ("/etc/shadow".into(), 0o644, 0),
                ("/etc/passwd".into(), 0o644, 0),
                ("/etc/sudoers".into(), 0o440, 1000),
            ],
            unattended_upgrades: Some(false),
            security_updates: Some(3),
            reboot_required: true,
            ..SystemFacts::default()
        };
        let items = audit(&HostScan::default(), &facts);
        assert!(
            items
                .iter()
                .any(|i| i.text.contains("/etc/shadow") && i.severity == Severity::Problem)
        );
        assert!(!items.iter().any(|i| i.text.contains("/etc/passwd")));
        assert!(
            items
                .iter()
                .any(|i| i.text.contains("/etc/sudoers") && i.text.contains("not owned by root"))
        );
        assert!(items.iter().any(|i| i.text.contains("3 security update")));
        assert!(items.iter().any(|i| i.text.contains("reboot is required")));
        let text = render(&items);
        assert!(text.contains("Summary:"));
    }

    #[test]
    fn firewall_state_is_reported_honestly() {
        let mut scan = HostScan::default();
        let msg = |s: &HostScan| {
            audit(s, &SystemFacts::default())
                .into_iter()
                .find(|i| i.area == "firewall")
                .unwrap()
        };
        assert_eq!(msg(&scan).severity, Severity::Warn);
        scan.firewall = Some("Status: inactive".into());
        assert!(msg(&scan).text.contains("off"));
        scan.firewall = Some("Status: active".into());
        assert_eq!(msg(&scan).severity, Severity::Ok);
    }
}
