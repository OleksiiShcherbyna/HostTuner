//! Drift: a picture of the server taken on purpose (users, SSH keys, listening ports, services
//! that start at boot), and later, what is different from it. It only reads, and writes one
//! file of its own.
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "/var/lib/hosttuner/baseline.txt";

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Report {
    /// When the picture was taken (seconds); 0 when there is none.
    pub saved: u64,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Services set to start at boot, one line each: `service ssh.service`.
fn enabled_services() -> Vec<String> {
    let out = Command::new("systemctl")
        .args([
            "list-unit-files",
            "--type=service",
            "--state=enabled",
            "--no-legend",
            "--plain",
        ])
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut lines: Vec<String> = out
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(|name| format!("service {name}"))
        .collect();
    lines.sort();
    lines
}

/// Files whose change matters: how the server is logged into, who may become root, what runs
/// on a timer, what is loaded before every program.
fn watched_files() -> Vec<String> {
    let mut paths: Vec<String> = [
        "/etc/ssh/sshd_config",
        "/etc/sudoers",
        "/etc/crontab",
        "/etc/pam.d/sshd",
        "/etc/pam.d/sudo",
        "/etc/ld.so.preload",
        "/etc/hosts",
    ]
    .iter()
    .map(|p| (*p).to_owned())
    .collect();
    for dir in [
        "/etc/ssh/sshd_config.d",
        "/etc/sudoers.d",
        "/etc/cron.d",
        "/etc/ssh",
    ] {
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                // In /etc/ssh only the public host keys: the private ones are not read.
                let wanted =
                    dir != "/etc/ssh" || name.starts_with("ssh_host_") && name.ends_with(".pub");
                if wanted && e.path().is_file() {
                    paths.push(e.path().to_string_lossy().into_owned());
                }
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

/// `file <path> <first 16 characters of the SHA-256>`, one line each, for the files there are.
fn file_lines() -> Vec<String> {
    let paths: Vec<String> = watched_files()
        .into_iter()
        .filter(|p| fs::metadata(p).is_ok())
        .collect();
    if paths.is_empty() {
        return Vec::new();
    }
    let out = Command::new("sha256sum")
        .args(&paths)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut lines: Vec<String> = out
        .lines()
        .filter_map(|l| {
            let (hash, path) = l.split_once("  ")?;
            Some(format!("file {path} {}", hash.get(..16)?))
        })
        .collect();
    lines.sort();
    lines
}

/// Programs that run with the owner's rights (set-uid, set-gid) in the usual program folders
/// and in places where nobody should leave one.
fn special_programs() -> Vec<String> {
    let out = Command::new("find")
        .args([
            "/usr", "/bin", "/sbin", "/opt", "/home", "/srv", "/tmp", "/var/tmp", "-xdev", "-type",
            "f", "-perm", "/6000",
        ])
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut lines: Vec<String> = out.lines().map(|l| format!("suid {l}")).collect();
    lines.sort();
    lines
}

fn lines_now() -> Vec<String> {
    let mut lines = crate::alerts::read_footprint();
    lines.extend(enabled_services());
    lines.extend(file_lines());
    lines.extend(special_programs());
    lines
}

pub fn save() -> Result<String> {
    crate::tui::ensure_root()?;
    let lines = lines_now();
    fs::create_dir_all("/var/lib/hosttuner")?;
    let text = format!("{}\n{}\n", now(), lines.join("\n"));
    fs::write(FILE, text).context("could not write the baseline")?;
    Ok(format!("The baseline is saved: {} facts.", lines.len()))
}

/// The words for one line of the picture.
fn say(line: &str, added: bool) -> String {
    let (kind, rest) = line.split_once(' ').unwrap_or(("", line));
    match (kind, added) {
        ("user", true) => format!("New user: {rest}"),
        ("user", false) => format!("User gone: {rest}"),
        ("key", true) => format!("New SSH key: {rest}"),
        ("key", false) => format!("SSH key gone: {rest}"),
        ("port", true) => format!("New listening port: {rest}"),
        ("port", false) => format!("Port no longer listening: {rest}"),
        ("service", true) => format!("Now starts at boot: {rest}"),
        ("service", false) => format!("No longer starts at boot: {rest}"),
        ("suid", true) => format!("New program that runs with its owner's rights: {rest}"),
        ("suid", false) => format!("Program with owner's rights gone: {rest}"),
        (_, true) => format!("New: {line}"),
        (_, false) => format!("Gone: {line}"),
    }
}

/// `file <path> <hash>` split into the path and the hash.
fn file_parts(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("file ")?.rsplit_once(' ')
}

/// What is in `now` and not in `before` (added), and the other way round (removed). A watched
/// file whose contents changed is one finding, not two.
fn compare(before: &[String], now: &[String]) -> (Vec<String>, Vec<String>) {
    let hash_of = |lines: &[String], path: &str| -> Option<String> {
        lines.iter().find_map(|l| {
            file_parts(l)
                .filter(|(p, _)| *p == path)
                .map(|(_, h)| h.to_owned())
        })
    };
    let mut added = Vec::new();
    let mut removed = Vec::new();
    for l in now.iter().filter(|l| !before.contains(l)) {
        match file_parts(l) {
            Some((path, _)) if hash_of(before, path).is_some() => {
                added.push(format!("File changed: {path}"))
            }
            Some((path, _)) => added.push(format!("New watched file: {path}")),
            None => added.push(say(l, true)),
        }
    }
    for l in before.iter().filter(|l| !now.contains(l)) {
        match file_parts(l) {
            Some((path, _)) if hash_of(now, path).is_some() => {}
            Some((path, _)) => removed.push(format!("Watched file gone: {path}")),
            None => removed.push(say(l, false)),
        }
    }
    (added, removed)
}

fn parse(text: &str) -> Option<(u64, Vec<String>)> {
    let mut lines = text.lines();
    let time = lines.next()?.trim().parse().ok()?;
    Some((time, lines.map(str::to_owned).collect()))
}

pub fn report() -> Report {
    let Some((saved, before)) = fs::read_to_string(FILE).ok().and_then(|t| parse(&t)) else {
        return Report::default();
    };
    let (added, removed) = compare(&before, &lines_now());
    Report {
        saved,
        added,
        removed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn what_is_new_and_what_is_gone_are_told_in_words() {
        let before = v(&["user root", "port 0.0.0.0:22", "service ssh.service"]);
        let now = v(&[
            "user root",
            "port 0.0.0.0:22",
            "port 0.0.0.0:4444",
            "user eve",
        ]);
        let (added, removed) = compare(&before, &now);
        assert_eq!(
            added,
            v(&["New listening port: 0.0.0.0:4444", "New user: eve"])
        );
        assert_eq!(removed, v(&["No longer starts at boot: ssh.service"]));
        assert_eq!(compare(&now, &now), (vec![], vec![]));
    }

    #[test]
    fn a_changed_file_is_one_finding() {
        let before = v(&["file /etc/ssh/sshd_config aaaa", "file /etc/gone bbbb"]);
        let now = v(&["file /etc/ssh/sshd_config cccc", "file /etc/new dddd"]);
        let (added, removed) = compare(&before, &now);
        assert_eq!(
            added,
            [
                "File changed: /etc/ssh/sshd_config",
                "New watched file: /etc/new"
            ]
        );
        assert_eq!(removed, ["Watched file gone: /etc/gone"]);
        let (a, _) = compare(&[], &v(&["suid /usr/bin/x"]));
        assert_eq!(
            a,
            ["New program that runs with its owner's rights: /usr/bin/x"]
        );
    }

    #[test]
    fn the_file_is_a_time_then_one_fact_a_line() {
        assert_eq!(
            parse("1700000000\nuser root\nport 0.0.0.0:22\n"),
            Some((1_700_000_000, v(&["user root", "port 0.0.0.0:22"])))
        );
        assert_eq!(parse("not a time\nuser root"), None);
        assert_eq!(parse(""), None);
    }
}
