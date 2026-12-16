//! Fixes for the findings of the baseline check that can be undone exactly: one kernel setting
//! or the permissions of one file. What was there before is written down first.
//! `ip_forward` is left out on purpose: switching it off cuts containers off the network.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const SYSCTL: [(&str, &str); 9] = [
    ("kernel.randomize_va_space", "2"),
    ("fs.suid_dumpable", "0"),
    ("net.ipv4.conf.all.send_redirects", "0"),
    ("net.ipv4.conf.all.accept_redirects", "0"),
    ("net.ipv6.conf.all.accept_redirects", "0"),
    ("net.ipv4.conf.all.accept_source_route", "0"),
    ("net.ipv4.conf.all.log_martians", "1"),
    ("net.ipv4.conf.all.rp_filter", "2"),
    ("net.ipv4.tcp_syncookies", "1"),
];

const FILES: [(&str, u32); 7] = [
    ("/etc/passwd", 0o644),
    ("/etc/group", 0o644),
    ("/etc/shadow", 0o640),
    ("/etc/gshadow", 0o640),
    ("/etc/ssh/sshd_config", 0o600),
    ("/etc/crontab", 0o600),
    ("/boot/grub/grub.cfg", 0o600),
];

/// `sysctl:<key>` or `mode:<path>`: the fixes there are.
pub fn known(id: &str) -> bool {
    match id.split_once(':') {
        Some(("sysctl", key)) => SYSCTL.iter().any(|s| s.0 == key),
        Some(("mode", path)) => FILES.iter().any(|f| f.0 == path),
        _ => false,
    }
}

fn under(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim_start_matches('/'))
}

/// Where the previous value of a fix is kept while it is in force.
fn record(root: &Path, id: &str) -> PathBuf {
    let name: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    under(root, "/var/lib/tunewright/cis").join(name)
}

pub fn applied(root: &Path, id: &str) -> bool {
    record(root, id).is_file()
}

fn dropin(root: &Path, key: &str) -> PathBuf {
    under(root, "/etc/sysctl.d").join(format!("99-tunewright-cis-{key}.conf"))
}

fn proc_file(root: &Path, key: &str) -> PathBuf {
    under(root, "/proc/sys").join(key.replace('.', "/"))
}

pub fn apply(root: &Path, id: &str) -> Result<String> {
    ensure!(known(id), "There is no fix `{id}`");
    ensure!(!applied(root, id), "`{id}` is already applied");
    let (kind, target) = id.split_once(':').context("bad id")?;
    let save = record(root, id);
    fs::create_dir_all(save.parent().context("no folder")?)?;
    if kind == "sysctl" {
        let wanted = SYSCTL.iter().find(|s| s.0 == target).context("no key")?.1;
        let file = proc_file(root, target);
        let before = fs::read_to_string(&file)?.trim().to_owned();
        fs::write(&save, &before)?;
        fs::write(&file, wanted)
            .inspect_err(|_| drop(fs::remove_file(&save)))
            .with_context(|| format!("could not set {target}"))?;
        fs::write(dropin(root, target), format!("{target} = {wanted}\n"))?;
        Ok(format!("{target} = {wanted} (was {before})"))
    } else {
        let limit = FILES.iter().find(|f| f.0 == target).context("no file")?.1;
        let file = under(root, target);
        let before = fs::metadata(&file)?.permissions().mode() & 0o7777;
        fs::write(&save, format!("{before:o}"))?;
        // Only takes bits away; a stricter mode stays stricter.
        fs::set_permissions(&file, fs::Permissions::from_mode(before & limit))?;
        Ok(format!("{target}: {before:o} -> {:o}", before & limit))
    }
}

pub fn undo(root: &Path, id: &str) -> Result<String> {
    ensure!(known(id), "There is no fix `{id}`");
    let save = record(root, id);
    let before = fs::read_to_string(&save).context("this fix was not applied by Tunewright")?;
    let (kind, target) = id.split_once(':').context("bad id")?;
    if kind == "sysctl" {
        let _ = fs::remove_file(dropin(root, target));
        fs::write(proc_file(root, target), &before)?;
    } else {
        let mode = u32::from_str_radix(&before, 8)?;
        fs::set_permissions(under(root, target), fs::Permissions::from_mode(mode))?;
    }
    fs::remove_file(save)?;
    Ok(format!("{target} is back to {before}"))
}

/// Reloads nothing by itself; `sshd` reads the mode of its file at the next start.
pub fn available() -> bool {
    Command::new("sysctl")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fix_and_its_undo_leave_things_as_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("proc/sys/fs")).unwrap();
        fs::create_dir_all(root.join("etc/sysctl.d")).unwrap();
        fs::write(root.join("proc/sys/fs/suid_dumpable"), "2\n").unwrap();
        fs::write(root.join("etc/crontab"), "x").unwrap();
        fs::set_permissions(root.join("etc/crontab"), fs::Permissions::from_mode(0o644)).unwrap();
        let mode = || {
            fs::metadata(root.join("etc/crontab"))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777
        };

        apply(root, "sysctl:fs.suid_dumpable").unwrap();
        apply(root, "mode:/etc/crontab").unwrap();
        assert!(applied(root, "sysctl:fs.suid_dumpable") && mode() == 0o600);
        assert!(apply(root, "mode:/etc/crontab").is_err());
        undo(root, "sysctl:fs.suid_dumpable").unwrap();
        undo(root, "mode:/etc/crontab").unwrap();
        assert_eq!(mode(), 0o644);
        assert_eq!(
            fs::read_to_string(root.join("proc/sys/fs/suid_dumpable")).unwrap(),
            "2"
        );
        assert!(!known("sysctl:net.ipv4.ip_forward") && !known("mode:/etc/x"));
        assert!(undo(root, "mode:/etc/crontab").is_err());
    }
}
