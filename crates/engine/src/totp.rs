//! A second step for SSH logins of one person: their key, then a six-digit code from an
//! authenticator app (TOTP, `libpam-google-authenticator`).
//!
//! It is the kind of change that can lock someone out, so it follows the rules of the other
//! SSH fixes: it is recorded in the fix journal, a systemd timer undoes it in five minutes
//! unless `ht fix confirm ID` is run from a NEW session, and everything it touched is put back
//! exactly. It refuses unless the person already logs in with a key and passwords are off,
//! and it never installs packages.
use crate::fixes::{
    CONFIRM_WINDOW, FixJournal, SshControl, accounts_with_keys, now_unix, restore_file, save,
    write_file,
};
use crate::{apply::OperationLock, network_guard::RollbackGuard};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{fs, path::Path, process::Command};

/// The name in the fix journal.
pub const FIX: &str = "ssh-totp";
const DROPIN: &str = "etc/ssh/sshd_config.d/00-hosttuner-totp.conf";
const PAM: &str = "etc/pam.d/sshd";
const PAM_MARK: &str = "# HostTuner totp";
const COMMON_AUTH: &str = "@include common-auth";
const HEADER: &str = "# Managed by HostTuner. Remove with: ht totp disable\n";

#[derive(Debug, Serialize)]
pub struct Status {
    /// `pam_google_authenticator.so` is installed.
    pub module: bool,
    pub enabled: bool,
    /// The person it is switched on for.
    pub user: Option<String>,
    /// The ID to give `ht fix confirm` / `ht fix rollback`.
    pub fix_id: Option<String>,
}

pub fn module_present(root: &Path) -> bool {
    ["usr/lib", "lib"].iter().any(|base| {
        fs::read_dir(root.join(base)).is_ok_and(|dirs| {
            dirs.flatten().any(|d| {
                d.path()
                    .join("security/pam_google_authenticator.so")
                    .exists()
            })
        }) || root
            .join(base)
            .join("security/pam_google_authenticator.so")
            .exists()
    })
}

fn valid_user(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(c))
}

fn home_of(root: &Path, user: &str) -> Option<String> {
    fs::read_to_string(root.join("etc/passwd"))
        .ok()?
        .lines()
        .find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.first() == Some(&user)).then(|| f.get(5).map(|h| (*h).to_owned()))?
        })
}

/// The newest journal of this fix that is still in force.
fn current(root: &Path) -> Option<FixJournal> {
    let mut found: Vec<FixJournal> = fs::read_dir(crate::fixes::journal_dir(root))
        .ok()?
        .flatten()
        .filter_map(|e| serde_json::from_slice::<FixJournal>(&fs::read(e.path()).ok()?).ok())
        .filter(|j| j.fix == FIX && matches!(j.state.as_str(), "applied" | "confirmed"))
        .collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found.pop()
}

pub fn status(root: &Path) -> Status {
    let j = current(root);
    Status {
        module: module_present(root),
        enabled: j.is_some(),
        user: j.as_ref().and_then(|j| {
            j.extra
                .iter()
                .find_map(|e| e.strip_prefix("user:").map(str::to_owned))
        }),
        fix_id: j.map(|j| j.id),
    }
}

/// Is this drop-in one that HostTuner wrote for the second step?
fn ours(text: &str) -> bool {
    text.starts_with(HEADER)
}

/// The text of the sshd drop-in for one person.
pub fn dropin_text(user: &str) -> String {
    format!(
        "{HEADER}KbdInteractiveAuthentication yes\nAuthenticationMethods publickey\n\
         Match User {user}\n    AuthenticationMethods publickey,keyboard-interactive\n"
    )
}

/// The PAM file for sshd with the password step replaced by the code step; `None` when its
/// layout is not the usual one (then nothing is changed).
pub fn pam_with_totp(text: &str) -> Option<String> {
    if text.contains(PAM_MARK) {
        return None;
    }
    let mut changed = false;
    let lines: Vec<String> = text
        .lines()
        .map(|l| {
            if !changed && l.trim() == COMMON_AUTH {
                changed = true;
                format!(
                    "{PAM_MARK}: was \"{COMMON_AUTH}\"\nauth required pam_google_authenticator.so"
                )
            } else {
                l.to_owned()
            }
        })
        .collect();
    changed.then(|| lines.join("\n") + "\n")
}

/// The refusals, in the order a person would fix them.
pub fn preconditions(root: &Path, user: &str, ssh: &dyn SshControl) -> Result<()> {
    ensure!(valid_user(user), "Not a user name: {user}");
    ensure!(
        home_of(root, user).is_some(),
        "There is no account {user} on this server"
    );
    ensure!(
        current(root).is_none(),
        "A second step is already switched on. Switch it off first: sudo ht totp disable"
    );
    ensure!(
        module_present(root),
        "Refused: the authenticator module is not installed. Install the package libpam-google-authenticator first (apt install libpam-google-authenticator); HostTuner does not install packages."
    );
    ensure!(
        accounts_with_keys(root).iter().any(|n| n == user),
        "Refused: {user} has no SSH key in authorized_keys. The code is a second step after the key, so the key must work first."
    );
    let eff = ssh.effective()?;
    ensure!(
        eff.get("passwordauthentication").map(String::as_str) == Some("no"),
        "Refused: password login over SSH is on. With it on, the code step could be walked around. Turn it off first (ht fix apply ssh-password-off)."
    );
    ensure!(
        ssh.key_login_seen(),
        "Refused: the log shows no successful key login in the last 7 days. Open a NEW session with your SSH key first, then run this again."
    );
    let pam = fs::read_to_string(root.join(PAM)).context("could not read /etc/pam.d/sshd")?;
    ensure!(
        pam_with_totp(&pam).is_some(),
        "Refused: /etc/pam.d/sshd does not have the usual `{COMMON_AUTH}` line, or was changed by HostTuner already"
    );
    Ok(())
}

/// Runs a program and returns its output, or the reason it failed.
pub type Runner<'a> = &'a dyn Fn(&str, &[&str]) -> Result<String>;

/// The real programs.
pub fn run_program(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("could not run {program}"))?;
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What the person needs to set up the app, shown once.
#[derive(Debug, Serialize)]
pub struct Enabled {
    pub fix_id: String,
    pub secret: String,
    pub uri: String,
}

pub fn enable(
    root: &Path,
    user: &str,
    ssh: &dyn SshControl,
    guard: &dyn RollbackGuard,
    run: Runner,
) -> Result<Enabled> {
    let _lock = OperationLock::acquire(root)?;
    preconditions(root, user, ssh)?;
    let home = home_of(root, user).context("no home folder")?;
    let secret_file = root
        .join(home.trim_start_matches('/'))
        .join(".google_authenticator");
    let pam_path = root.join(PAM);
    let dropin = root.join(DROPIN);
    let pam_before = fs::read_to_string(&pam_path)?;
    ensure!(
        !dropin.exists(),
        "Refused: {} exists already",
        dropin.display()
    );
    ssh.validate()
        .context("The current sshd configuration is already invalid; nothing was changed")?;

    let had_secret = secret_file.exists();
    if !had_secret {
        run(
            "/usr/sbin/runuser",
            &[
                "-u",
                user,
                "--",
                "google-authenticator",
                "-t",
                "-d",
                "-f",
                "-r",
                "3",
                "-R",
                "30",
                "-w",
                "3",
                "-e",
                "0",
                "-q",
                "-s",
                &secret_file.to_string_lossy(),
            ],
        )
        .context("the secret could not be made; nothing was changed")?;
    }
    let secret = fs::read_to_string(&secret_file)
        .ok()
        .and_then(|t| t.lines().next().map(|l| l.trim().to_owned()))
        .filter(|s| !s.is_empty())
        .context("the secret file is empty; nothing was changed")?;

    let txid = format!("{}-{}", now_unix(), std::process::id());
    let journal = FixJournal {
        id: txid.clone(),
        fix: FIX.into(),
        state: "applied".into(),
        deadline_unix: now_unix() + CONFIRM_WINDOW,
        file: dropin.display().to_string(),
        previous: None,
        extra: vec![
            format!("user:{user}"),
            format!("secret:{}", if had_secret { "kept" } else { "made" }),
            format!("secretfile:{}", secret_file.display()),
            format!("pam:{pam_before}"),
        ],
    };
    save(root, &journal)?;
    guard
        .arm(&txid)
        .context("could not arm the rollback timer; nothing was changed")?;
    let back = |reason: anyhow::Error| -> anyhow::Error {
        let restored = undo(root, &journal, ssh);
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
            Ok(_) => reason.context("The change was undone and sshd was left as it was"),
            Err(e) => reason.context(format!(
                "Undo did not finish: {e:#}. Run: sudo ht fix rollback {txid}"
            )),
        }
    };
    let new_pam = pam_with_totp(&pam_before).context("unexpected PAM file")?;
    if let Err(e) = write_file(&pam_path, &new_pam) {
        return Err(back(e));
    }
    if let Err(e) = write_file(&dropin, &dropin_text(user)) {
        return Err(back(e));
    }
    if let Err(e) = ssh.validate().and_then(|_| ssh.reload()) {
        return Err(back(e));
    }
    let host = fs::read_to_string(root.join("etc/hostname"))
        .map(|h| h.trim().to_owned())
        .unwrap_or_else(|_| "server".into());
    Ok(Enabled {
        fix_id: txid,
        uri: format!("otpauth://totp/{user}@{host}?secret={secret}&issuer=HostTuner"),
        secret,
    })
}

/// Puts back what `enable` changed: the PAM file, the drop-in, a secret it made.
pub fn undo(root: &Path, j: &FixJournal, ssh: &dyn SshControl) -> Result<String> {
    let pam_path = root.join(PAM);
    if let Ok(current) = fs::read_to_string(&pam_path)
        && current.contains(PAM_MARK)
    {
        let before = j
            .extra
            .iter()
            .find_map(|e| e.strip_prefix("pam:"))
            .context("the journal has no copy of the PAM file")?;
        write_file(&pam_path, before)?;
    }
    let dropin = Path::new(&j.file);
    if dropin.exists() {
        ensure!(
            ours(&fs::read_to_string(dropin).unwrap_or_default()),
            "Refused: {} was changed by someone else",
            dropin.display()
        );
    }
    restore_file(dropin, None)?;
    if j.extra.iter().any(|e| e == "secret:made")
        && let Some(file) = j.extra.iter().find_map(|e| e.strip_prefix("secretfile:"))
    {
        let _ = fs::remove_file(file);
    }
    ssh.validate()
        .context("sshd rejects the restored configuration")?;
    ssh.reload()?;
    Ok(FIX.into())
}

/// Switches the second step off again (the fix journal's undo, by the newest record).
pub fn disable(root: &Path, ssh: &dyn SshControl, guard: &dyn RollbackGuard) -> Result<String> {
    let j = current(root).context("The second step is not switched on")?;
    crate::fixes::rollback(root, &j.id, ssh, guard)?;
    Ok(j.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAM_TEXT: &str = "# PAM configuration for the Secure Shell service\n\n@include common-auth\naccount    required     pam_nologin.so\n@include common-account\n";

    #[test]
    fn the_password_step_is_replaced_by_the_code_step() {
        let new = pam_with_totp(PAM_TEXT).unwrap();
        assert!(new.contains("auth required pam_google_authenticator.so"));
        assert!(!new.lines().any(|l| l.trim() == COMMON_AUTH));
        assert!(new.contains("account    required     pam_nologin.so"));
        // Done once only, and not on an unusual file.
        assert!(pam_with_totp(&new).is_none());
        assert!(pam_with_totp("auth required pam_unix.so\n").is_none());
    }

    #[test]
    fn the_drop_in_names_the_person_and_keeps_the_key() {
        let t = dropin_text("alice");
        assert!(t.starts_with(HEADER));
        assert!(t.contains(
            "Match User alice\n    AuthenticationMethods publickey,keyboard-interactive"
        ));
        // Everyone else stays on the key alone.
        assert!(t.contains("\nAuthenticationMethods publickey\n"));
    }

    #[test]
    fn the_drop_in_is_recognised_as_ours_and_others_are_not() {
        assert!(ours(&dropin_text("alice")));
        assert!(!ours("PermitRootLogin no\n"));
    }

    #[test]
    fn user_names_are_checked() {
        assert!(valid_user("alice") && valid_user("_svc-1"));
        assert!(!valid_user("") && !valid_user("A") && !valid_user("a b") && !valid_user("a;b"));
        assert!(!valid_user("-x"));
    }

    #[test]
    fn nothing_is_in_force_on_a_clean_root() {
        let s = status(Path::new("/nonexistent-root"));
        assert!(!s.enabled && !s.module && s.user.is_none());
    }
}
