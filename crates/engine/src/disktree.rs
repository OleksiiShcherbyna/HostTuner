//! "What ate the disk": one folder at a time with the size of everything in it, and removing what
//! the person picks. Removal is allowed only in places that hold people's and programs' data;
//! system folders, service databases and login keys are refused whatever the confirmation says.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    os::unix::fs::MetadataExt,
    path::{Component, Path},
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub path: String,
    pub bytes: u64,
    pub dir: bool,
    pub removable: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Tree {
    pub path: String,
    pub bytes: u64,
    /// Largest first.
    pub entries: Vec<Entry>,
    /// The walk ran out of time: sizes are missing, not zero.
    pub incomplete: bool,
}

fn parts(path: &str) -> Option<Vec<&str>> {
    let p = Path::new(path);
    let plain = p.is_absolute()
        && !path.chars().any(char::is_control)
        && p.components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    plain.then(|| path.split('/').filter(|s| !s.is_empty()).collect())
}

/// Whether the rules allow removing this path at all. It says nothing about links on the way,
/// which `remove` checks on the real system.
pub fn allowed(path: &str) -> bool {
    let Some(p) = parts(path) else {
        return false;
    };
    // Login keys and account settings, wherever they are.
    if p.iter().any(|s| matches!(*s, ".ssh" | ".gnupg")) {
        return false;
    }
    match p.as_slice() {
        ["var", "log" | "tmp" | "cache" | "crash" | "backups", _, ..] => {
            !matches!(p[2], "journal" | "apt" | "debconf")
        }
        // Not the home itself, and not the hidden settings at its top.
        ["home", _, first, ..] => !first.starts_with('.') || *first == ".cache" || p.len() > 3,
        ["root", first, ..] => !first.starts_with('.') || *first == ".cache" || p.len() > 2,
        ["srv" | "opt" | "tmp", _, ..] | ["var", "www", _, ..] => true,
        _ => false,
    }
}

/// Lists a folder. Docker's own storage is not entered: its files are not to be removed by hand.
pub fn list(path: &str) -> Result<Tree> {
    ensure!(parts(path).is_some(), "Give a full path");
    let folder = Path::new(path);
    ensure!(folder.is_dir(), "{path} is not a folder");
    let out = Command::new("nice")
        .args(["-n", "19", "ionice", "-c3", "timeout", "60", "du"])
        .args(["-x", "-a", "-d1", "-B1"])
        .args([
            "--exclude=/proc",
            "--exclude=/sys",
            "--exclude=/var/lib/docker",
        ])
        .args(["--exclude=/var/lib/containerd", "--", path])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("du is not available")?;
    let mut tree = Tree {
        path: path.to_owned(),
        incomplete: out.status.code() == Some(124),
        ..Default::default()
    };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some((n, p)) = line.split_once('\t') else {
            continue;
        };
        let Ok(bytes) = n.parse::<u64>() else {
            continue;
        };
        if p == path {
            tree.bytes = bytes;
            continue;
        }
        let dir = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
        tree.entries.push(Entry {
            path: p.to_owned(),
            bytes,
            dir,
            removable: allowed(p),
        });
    }
    tree.entries.sort_by_key(|e| std::cmp::Reverse(e.bytes));
    tree.entries.truncate(40);
    Ok(tree)
}

/// Removes one file or folder that the rules allow.
pub fn remove(path: &str) -> Result<String> {
    ensure!(allowed(path), "{path} is not a place to remove things from");
    let target = Path::new(path);
    let meta = std::fs::symlink_metadata(target).with_context(|| format!("{path} is not there"))?;
    let parent = target.parent().context("no parent folder")?;
    ensure!(
        std::fs::canonicalize(parent).is_ok_and(|real| real == parent),
        "{path} is reached through a link; open the real folder"
    );
    let mut args = vec!["rm", "-rf", "--one-file-system", "--", path];
    // In someone's home, remove as its owner, so that a link swapped in cannot reach further.
    let user;
    if path.starts_with("/home/") && meta.uid() != 0 {
        user = std::fs::read_to_string("/etc/passwd")?
            .lines()
            .find_map(|l| {
                let f: Vec<&str> = l.split(':').collect();
                (f.get(2)?.parse::<u32>().ok()? == meta.uid()).then(|| f[0].to_owned())
            })
            .context("the owner of this file has no account")?;
        args.splice(0..0, ["runuser", "-u", &user, "--"]);
    }
    let out = Command::new(args[0])
        .args(&args[1..])
        .stdin(Stdio::null())
        .output()?;
    ensure!(
        out.status.success(),
        "could not remove: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(format!("Removed {path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_places_and_keys_are_never_removable() {
        for no in [
            "/",
            "/etc",
            "/etc/passwd",
            "/usr/bin/bash",
            "/var",
            "/var/log",
            "/var/lib/postgresql/16",
            "/var/log/journal/abc",
            "/home",
            "/home/a",
            "/home/a/.bashrc",
            "/home/a/.ssh",
            "/home/a/project/.ssh/key",
            "/root/.profile",
            "/srv",
            "/var/log/../lib/x",
            "relative/path",
            "/tmp/a\nb",
        ] {
            assert!(!allowed(no), "{no}");
        }
        for yes in [
            "/var/log/suricata/eve.json",
            "/var/cache/thing",
            "/home/a/downloads",
            "/home/a/.cache",
            "/home/a/.npm/_cacache",
            "/root/dump.sql",
            "/srv/old-site",
            "/tmp/x",
        ] {
            assert!(allowed(yes), "{yes}");
        }
    }
}
