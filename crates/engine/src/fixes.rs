//! Security fixes, applied one at a time. Each fix is one drop-in file for sshd with a preview,
//! a validation by `sshd -t`, a persistent rollback timer and a confirmation from a NEW session.
//! Tunewright never edits the main sshd_config and never overwrites a file it did not write.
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
const HEADER: &str = "# Managed by Tunewright. Remove with: tw fix rollback ID\n";

pub struct FixInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub settings: &'static [(&'static str, &'static str)],
    pub effect: &'static str,
    pub risk: &'static str,
}

pub const FIXES: [FixInfo; 2] = [
    FixInfo {
        id: "ssh-root-login-off",
        title: "Turn off root login over SSH",
        settings: &[("PermitRootLogin", "no")],
        effect: "Nobody can log in as root over SSH. Administrators use their own account and sudo.",
        risk: "If root is the only account you can log in with, you lose SSH access. Tunewright refuses when no other admin account exists.",
    },
    FixInfo {
        id: "ssh-password-off",
        title: "Turn off password login over SSH",
        settings: &[
            ("PasswordAuthentication", "no"),
            ("KbdInteractiveAuthentication", "no"),
        ],
        effect: "Only SSH keys can log in. Password guessing attacks stop working.",
        risk: "If your key does not work you lose SSH access. Tunewright requires a key login seen in the log and a typed confirmation, and rolls back unless you confirm from a NEW session.",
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
    fn key_login_seen(&self) -> bool {
        ["ssh", "sshd"].iter().any(|unit| {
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
        })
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
}

fn dropin_path(root: &Path, fix: &str) -> PathBuf {
    root.join(format!("etc/ssh/sshd_config.d/00-tunewright-{fix}.conf"))
}
fn journal_dir(root: &Path) -> PathBuf {
    root.join("var/lib/tunewright/fixes")
}
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}
fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn dropin_text(fix: &FixInfo) -> String {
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
        _ => {}
    }
    Ok(())
}

pub fn preview(root: &Path, id: &str, ssh: &dyn SshControl) -> anyhow::Result<String> {
    let fix = info(id)?;
    let path = dropin_path(root, id);
    let mut text = format!(
        "FIX: {}\n\nWhat changes:\n  File {} (new)\n",
        fix.title,
        path.display()
    );
    for line in dropin_text(fix).lines() {
        text.push_str(&format!("    {line}\n"));
    }
    text.push_str(&format!("\nEffect: {}\nRisk: {}\n", fix.effect, fix.risk));
    text.push_str(&format!(
        "\nSafety:\n  - sshd -t checks the configuration before it is used\n  - existing sessions stay open\n  - unless you confirm from a NEW session within {} minutes, the change is undone automatically\n  - undo by hand: sudo tw fix rollback ID\n",
        CONFIRM_WINDOW / 60
    ));
    match preconditions(root, fix, ssh) {
        Ok(()) => text.push_str("\nConditions: met.\n"),
        Err(e) => text.push_str(&format!("\nConditions: NOT met. {e}\n")),
    }
    Ok(text)
}

fn save(root: &Path, j: &FixJournal) -> anyhow::Result<()> {
    let dir = journal_dir(root);
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join(format!("{}.json", j.id)),
        serde_json::to_vec_pretty(j)?,
    )?;
    Ok(())
}
fn load(root: &Path, id: &str) -> anyhow::Result<FixJournal> {
    anyhow::ensure!(safe_id(id), "Invalid fix ID");
    let path = journal_dir(root).join(format!("{id}.json"));
    serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("no fix record {}", path.display()))?,
    )
    .context("could not parse the fix record")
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
    let path = dropin_path(root, id);
    let previous = match fs::read_to_string(&path) {
        Ok(old) => {
            anyhow::ensure!(
                old.starts_with(HEADER),
                "Refused: {} exists and was not written by Tunewright",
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
                "Undo did not finish: {e:#}. Run: sudo tw fix rollback {txid}"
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

fn write_file(path: &Path, text: &str) -> anyhow::Result<()> {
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

fn restore_file(path: &Path, previous: Option<&str>) -> anyhow::Result<()> {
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
    let path = PathBuf::from(&j.file);
    if path.exists() {
        let current = fs::read_to_string(&path).unwrap_or_default();
        anyhow::ensure!(
            current.starts_with(HEADER),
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
    t.push_str("\nUse: tw fix preview ID, then sudo tw fix apply ID. Unconfirmed changes are undone automatically.\n");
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
}
