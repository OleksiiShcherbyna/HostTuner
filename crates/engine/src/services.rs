//! Every system service: what it is, whether it runs, whether it starts at boot, and the last
//! lines it wrote. It can be started, stopped, restarted, and switched on or off at boot,
//! except the ones that would cut the session, the network or all containers.
use crate::ops;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    collections::HashMap,
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Serialize)]
pub struct Service {
    pub name: String,
    /// What it is, in the words of its author.
    pub about: String,
    /// `active`, `inactive`, `failed`, `activating`, ...
    pub state: String,
    /// `running`, `exited`, `dead`, ...
    pub sub: String,
    /// `enabled`, `disabled`, `static`, `masked` or empty when unknown.
    pub boot: String,
    /// Whether Tunewright will start, restart or switch it on.
    pub controllable: bool,
    /// Whether it will also stop it or switch it off at boot.
    pub stoppable: bool,
}

/// Restarting these is safe; stopping them locks the person out or leaves the server unmanaged.
const LIFELINE: [&str; 8] = [
    "ssh",
    "sshd",
    "systemd-",
    "networking",
    "cloud-",
    "ufw",
    "firewalld",
    "polkit",
];

pub fn may_stop(name: &str) -> bool {
    ops::may_restart(name) && !LIFELINE.iter().any(|n| name.starts_with(n))
}

pub const ACTIONS: [&str; 5] = ["start", "stop", "restart", "enable", "disable"];

fn output(program: &str, args: &[&str]) -> Result<std::process::Output> {
    Ok(Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()?)
}

/// `systemctl list-unit-files --type=service --plain --no-legend`.
pub fn parse_boot(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.to_owned(), words.next()?.to_owned()))
        })
        .collect()
}

/// `systemctl list-units --type=service --all --plain --no-legend`, failed and running first.
pub fn parse_units(text: &str, boot: &HashMap<String, String>) -> Vec<Service> {
    let mut found: Vec<Service> = text
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().skip_while(|w| !w.contains('.'));
            let name = words.next()?.to_owned();
            let load = words.next()?;
            let state = words.next()?.to_owned();
            let sub = words.next()?.to_owned();
            // A unit something refers to but that is not installed is of no interest.
            (name.ends_with(".service") && load != "not-found").then(|| Service {
                about: words.collect::<Vec<_>>().join(" "),
                // An instance `a@b.service` is switched by its template `a@.service`.
                boot: boot.get(&name).cloned().unwrap_or_default(),
                controllable: ops::may_restart(&name),
                stoppable: may_stop(&name),
                name,
                state,
                sub,
            })
        })
        .collect();
    let rank = |s: &Service| match (s.state.as_str(), s.sub.as_str()) {
        ("failed", _) => 0,
        (_, "running") => 1,
        _ => 2,
    };
    found.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.name.cmp(&b.name)));
    found
}

pub fn list() -> Result<Vec<Service>> {
    let units = output(
        "systemctl",
        &[
            "list-units",
            "--type=service",
            "--all",
            "--plain",
            "--no-legend",
        ],
    )?;
    ensure!(units.status.success(), "systemd does not answer");
    let files = output(
        "systemctl",
        &[
            "list-unit-files",
            "--type=service",
            "--plain",
            "--no-legend",
        ],
    )?;
    Ok(parse_units(
        &String::from_utf8_lossy(&units.stdout),
        &parse_boot(&String::from_utf8_lossy(&files.stdout)),
    ))
}

fn known_name(name: &str) -> bool {
    name.ends_with(".service")
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-\\:".contains(c))
}

/// The last lines a service wrote.
pub fn log(name: &str) -> Result<Vec<String>> {
    ensure!(known_name(name), "not a service name: {name}");
    let out = output(
        "journalctl",
        &["-u", name, "-n", "40", "--no-pager", "-o", "short"],
    )?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.chars().take(300).collect())
        .collect())
}

pub fn control(action: &str, name: &str) -> Result<()> {
    crate::tui::ensure_root()?;
    ensure!(ACTIONS.contains(&action), "unknown action: {action}");
    ensure!(
        ops::may_restart(name),
        "Tunewright does not {action} {name}: the session, the network or every container depends on it."
    );
    ensure!(
        !matches!(action, "stop" | "disable") || may_stop(name),
        "Tunewright does not {action} {name}: you could lose your way into the server."
    );
    let out = output("systemctl", &[action, name])?;
    ensure!(
        out.status.success(),
        "systemctl {action} {name} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_read_and_the_broken_come_first() {
        let boot = parse_boot("nginx.service enabled enabled\nssh.service disabled enabled\n");
        let list = parse_units(
            "cron.service loaded inactive dead Regular jobs\n\
             nginx.service loaded active running A web server\n\
             gone.service not-found inactive dead gone.service\n\
             ● app.service loaded failed failed My app\n\
             ssh.service loaded active running OpenBSD Secure Shell server\n",
            &boot,
        );
        let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "app.service",
                "nginx.service",
                "ssh.service",
                "cron.service"
            ]
        );
        assert_eq!(list[1].boot, "enabled");
        assert_eq!(list[1].about, "A web server");
        assert!(list[1].controllable && list[1].stoppable);
        // SSH may be restarted, never stopped.
        assert!(list[2].controllable && !list[2].stoppable);
        assert!(!known_name("-x.service") && !known_name("a b.service"));
    }
}
