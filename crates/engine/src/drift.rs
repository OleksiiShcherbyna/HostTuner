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

fn lines_now() -> Vec<String> {
    let mut lines = crate::alerts::read_footprint();
    lines.extend(enabled_services());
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
        (_, true) => format!("New: {line}"),
        (_, false) => format!("Gone: {line}"),
    }
}

/// What is in `now` and not in `before` (added), and the other way round (removed).
fn compare(before: &[String], now: &[String]) -> (Vec<String>, Vec<String>) {
    let added = now
        .iter()
        .filter(|l| !before.contains(l))
        .map(|l| say(l, true))
        .collect();
    let removed = before
        .iter()
        .filter(|l| !now.contains(l))
        .map(|l| say(l, false))
        .collect();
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
    fn the_file_is_a_time_then_one_fact_a_line() {
        assert_eq!(
            parse("1700000000\nuser root\nport 0.0.0.0:22\n"),
            Some((1_700_000_000, v(&["user root", "port 0.0.0.0:22"])))
        );
        assert_eq!(parse("not a time\nuser root"), None);
        assert_eq!(parse(""), None);
    }
}
