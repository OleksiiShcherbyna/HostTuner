//! Everyday operations around tuning: change history, services waiting for a restart, the
//! backup made before an upgrade, and the saved report.
use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Kind {
    /// Settings applied by a profile (`tw rollback ID`).
    Settings,
    /// A security fix (`tw fix rollback ID`).
    Fix,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Change {
    pub kind: Kind,
    pub id: String,
    pub state: String,
    pub unix_time: u64,
    pub what: Vec<String>,
}

impl Change {
    pub fn can_undo(&self) -> bool {
        // `prepared` is a settings change that was interrupted half way.
        matches!(
            self.state.as_str(),
            "applied" | "confirmed" | "rollback_failed"
        ) || (self.kind == Kind::Settings && self.state == "prepared")
    }

    pub fn command(&self) -> String {
        match self.kind {
            Kind::Settings => format!("sudo tw rollback {}", self.id),
            Kind::Fix => format!("sudo tw fix rollback {}", self.id),
        }
    }
}

fn read_json_dir(dir: &Path) -> Vec<serde_json::Value> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&fs::read(e.path()).ok()?).ok())
        .collect()
}

/// Everything Tunewright changed on this server, newest first. Needs root to read the journals.
pub fn history(root: &Path) -> Vec<Change> {
    let text = |v: &serde_json::Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
    let time = |id: &str| {
        id.split('-')
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            // Transaction IDs may carry milliseconds or nanoseconds.
            .map(|n| {
                let mut n = n;
                while n > 100_000_000_000 {
                    n /= 1000;
                }
                n
            })
            .unwrap_or(0)
    };
    let mut out = Vec::new();
    for v in read_json_dir(&root.join("var/lib/tunewright/transactions")) {
        let id = text(&v, "id");
        out.push(Change {
            kind: Kind::Settings,
            unix_time: time(&id),
            state: text(&v, "state"),
            what: v["entries"]
                .as_array()
                .map(|a| a.iter().map(|e| text(e, "key")).collect())
                .unwrap_or_default(),
            id,
        });
    }
    for v in read_json_dir(&crate::fixes::journal_dir(root)) {
        let id = text(&v, "id");
        out.push(Change {
            kind: Kind::Fix,
            unix_time: time(&id),
            state: text(&v, "state"),
            what: vec![text(&v, "fix")],
            id,
        });
    }
    out.sort_by(|a, b| b.unix_time.cmp(&a.unix_time).then(b.id.cmp(&a.id)));
    out
}

pub fn undo(change: &Change) -> Result<String> {
    crate::tui::ensure_root()?;
    let root = Path::new("/");
    match change.kind {
        Kind::Settings => crate::apply::rollback(root, &change.id),
        Kind::Fix => crate::fixes::rollback(
            root,
            &change.id,
            &crate::fixes::RealSsh,
            &crate::network_guard::SystemdFixGuard,
        ),
    }
}

/// `NEEDRESTART-SVC: name.service` lines of `needrestart -b`.
pub fn parse_needrestart(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("NEEDRESTART-SVC:"))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Services still running old code after an upgrade. Needs root for a complete answer.
pub fn services_to_restart() -> Result<Vec<String>> {
    let out = Command::new("needrestart")
        .args(["-b", "-r", "l"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .context("needrestart is not installed (apt install needrestart)")?;
    anyhow::ensure!(
        out.status.success(),
        "needrestart failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(parse_needrestart(&String::from_utf8_lossy(&out.stdout)))
}

/// Restarting these can cut off the session, the network or every container at once.
const NEVER_RESTART: [&str; 17] = [
    "dbus",
    "systemd-logind",
    "user@",
    "getty@",
    "serial-getty@",
    "init",
    "NetworkManager",
    "systemd-networkd",
    "gdm",
    "lightdm",
    "sddm",
    "display-manager",
    "libvirt",
    "openvpn",
    "wg-quick",
    "docker",
    "containerd",
];

pub fn may_restart(service: &str) -> bool {
    service.ends_with(".service")
        && !service.starts_with('-')
        && service
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-\\".contains(c))
        && !NEVER_RESTART.iter().any(|n| service.starts_with(n))
}

pub fn restart_service(service: &str) -> Result<()> {
    crate::tui::ensure_root()?;
    anyhow::ensure!(
        may_restart(service),
        "Tunewright does not restart {service}: restart it yourself or reboot at a time that suits you."
    );
    let out = Command::new("systemctl")
        .args(["restart", service])
        .stdin(Stdio::null())
        .output()?;
    anyhow::ensure!(
        out.status.success(),
        "systemctl restart {service} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

/// Package versions and /etc, saved before an upgrade. It does not roll the upgrade back, but
/// it says what was installed and keeps the old configuration. The directory holds secrets
/// from /etc, so only root can open it.
pub fn backup_before_upgrade() -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    crate::tui::ensure_root()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let dir = PathBuf::from(format!("/var/backups/tunewright/{stamp}"));
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let packages = Command::new("dpkg-query")
        .args(["-W", "-f=${Package}=${Version}\n"])
        .output()
        .context("could not list the installed packages")?;
    anyhow::ensure!(packages.status.success(), "dpkg-query failed");
    fs::write(dir.join("packages.txt"), packages.stdout)?;
    let archive = dir.join("etc.tar.gz");
    let status = Command::new("tar")
        .args(["-czf"])
        .arg(&archive)
        .args(["-C", "/", "etc"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    // tar returns 1 when a file changed while being read; the archive is still complete.
    anyhow::ensure!(
        matches!(status.code(), Some(0 | 1)),
        "could not archive /etc"
    );
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o600))?;
    // Each copy of /etc takes space: keep the five newest.
    if let Ok(entries) = fs::read_dir("/var/backups/tunewright") {
        let mut old: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        old.sort();
        for path in old.iter().rev().skip(5) {
            let _ = fs::remove_dir_all(path);
        }
    }
    Ok(dir)
}

/// Writes the full report as HTML into `dir` and returns its path.
pub fn save_report(dir: &Path, profile: &str) -> Result<PathBuf> {
    let text = crate::fullreport::collect(Path::new("/"), profile)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let path = dir.join(format!("tunewright-report-{stamp}.html"));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(
        &mut options
            .open(&path)
            .with_context(|| format!("could not create {}", path.display()))?,
        crate::fullreport::to_html(&text).as_bytes(),
    )?;
    // Under sudo, hand the file to the person who asked for it.
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u32>().ok());
    if let (Some(uid), Some(gid)) = (number("SUDO_UID"), number("SUDO_GID")) {
        std::os::unix::fs::chown(&path, Some(uid), Some(gid))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_reads_both_journals_newest_first() {
        let root = tempfile::tempdir().unwrap();
        let tx = root.path().join("var/lib/tunewright/transactions");
        fs::create_dir_all(&tx).unwrap();
        fs::write(
            tx.join("1000-1.json"),
            r#"{"id":"1000-1","state":"rolled_back","entries":[{"key":"vm.swappiness"}]}"#,
        )
        .unwrap();
        let fixes = crate::fixes::journal_dir(root.path());
        fs::create_dir_all(&fixes).unwrap();
        fs::write(
            fixes.join("2000-7.json"),
            r#"{"id":"2000-7","state":"applied","fix":"auto-updates-on"}"#,
        )
        .unwrap();
        let list = history(root.path());
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].command(), "sudo tw fix rollback 2000-7");
        assert!(list[0].can_undo() && !list[1].can_undo());
        assert_eq!(list[1].what, ["vm.swappiness"]);
    }

    #[test]
    fn only_safe_services_are_restarted() {
        let text =
            "NEEDRESTART-VER: 3.6\nNEEDRESTART-SVC: nginx.service\nNEEDRESTART-SVC: dbus.service\n";
        assert_eq!(parse_needrestart(text), ["nginx.service", "dbus.service"]);
        assert!(may_restart("nginx.service") && may_restart("ssh.service"));
        for bad in [
            "docker.service",
            "systemd-networkd.service",
            "dbus.service",
            "user@1000.service",
            "-x.service",
            "a b.service",
            "nginx",
        ] {
            assert!(!may_restart(bad), "{bad}");
        }
    }
}
