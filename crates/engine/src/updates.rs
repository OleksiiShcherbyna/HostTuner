//! Package updates through apt: what is waiting, what an upgrade would do, and running it.
//! An upgrade cannot be rolled back, so nothing here runs without a typed confirmation in the
//! caller, nothing is ever removed, and the server is never rebooted.
use anyhow::{Context, Result};
use std::{
    fs,
    io::Write,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Package {
    pub name: String,
    /// Empty when the upgrade would install it as a new dependency.
    pub old: String,
    pub new: String,
    pub security: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// `apt-get update`: fetch the package lists, change no package.
    Refresh,
    All,
    Only(Vec<String>),
}

/// `Inst name [old] (new origin [arch])` lines of `apt-get -s`.
pub fn parse_simulation(text: &str) -> Vec<Package> {
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("Inst ")?;
            let (name, rest) = rest.split_once(' ')?;
            let old = rest
                .strip_prefix('[')
                .and_then(|r| r.split_once(']'))
                .map_or("", |(old, _)| old);
            let inside = rest.split_once('(')?.1;
            Some(Package {
                name: name.to_owned(),
                old: old.to_owned(),
                new: inside.split(' ').next()?.to_owned(),
                security: inside.contains("-security") || inside.contains("Debian-Security"),
            })
        })
        .collect()
}

/// Debian package names (with an optional `:arch`); never something apt reads as an option.
pub fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.:".contains(c))
        && !name.ends_with('-')
}

/// Arguments for apt-get. Configuration files changed by the administrator are kept.
pub fn arguments(action: &Action) -> Result<Vec<String>> {
    const KEEP: [&str; 6] = [
        "-o",
        "Dpkg::Options::=--force-confdef",
        "-o",
        "Dpkg::Options::=--force-confold",
        "-o",
        "DPkg::Lock::Timeout=60",
    ];
    let mut args: Vec<String> = KEEP.iter().map(|s| (*s).to_owned()).collect();
    let words: &[&str] = match action {
        Action::Refresh => &["update", "--error-on=any"],
        Action::All => &["upgrade", "--no-remove", "-y"],
        Action::Only(_) => &["install", "--only-upgrade", "--no-remove", "-y"],
    };
    args.extend(words.iter().map(|s| (*s).to_owned()));
    if let Action::Only(names) = action {
        anyhow::ensure!(!names.is_empty(), "No package is selected");
        for name in names {
            anyhow::ensure!(valid_name(name), "Unexpected package name `{name}`");
        }
        args.extend(names.iter().cloned());
    }
    Ok(args)
}

fn simulate_args(action: &Action) -> Result<Vec<String>> {
    let mut args = arguments(action)?;
    args.retain(|a| a != "-y");
    args.insert(0, "-s".into());
    Ok(args)
}

/// What the action would install, without changing anything. Works without root.
pub fn simulate(action: &Action) -> Result<Vec<Package>> {
    let out = Command::new("apt-get")
        .args(simulate_args(action)?)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .context("apt-get is not available; updates are supported on Debian and Ubuntu")?;
    anyhow::ensure!(
        out.status.success(),
        "apt-get could not work out the update: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(parse_simulation(&String::from_utf8_lossy(&out.stdout)))
}

/// `name/suite[,suite] new arch [upgradable from: old]` lines of `apt list --upgradable`.
pub fn parse_upgradable(text: &str) -> Vec<Package> {
    text.lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once('/')?;
            let mut fields = rest.split_whitespace();
            let suites = fields.next()?;
            let new = fields.next()?;
            let old = line.split_once("[upgradable from: ")?.1.strip_suffix(']')?;
            Some(Package {
                name: name.to_owned(),
                old: old.to_owned(),
                new: new.to_owned(),
                security: suites.contains("-security"),
            })
        })
        .collect()
}

/// Waiting updates according to the package lists on disk, security ones first. `apt list`
/// is used because a simulated upgrade can take most of a minute when hundreds wait.
pub fn available() -> Result<Vec<Package>> {
    let out = Command::new("apt")
        .args(["list", "--upgradable"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .context("apt is not available; updates are supported on Debian and Ubuntu")?;
    anyhow::ensure!(out.status.success(), "apt could not list the updates");
    let mut list = parse_upgradable(&String::from_utf8_lossy(&out.stdout));
    list.sort_by(|a, b| b.security.cmp(&a.security).then(a.name.cmp(&b.name)));
    Ok(list)
}

pub struct Running {
    pub child: Child,
    pub log: PathBuf,
}

/// Starts apt-get in its own session with its output in a log file, so that closing the
/// program or losing the SSH connection does not interrupt dpkg half way.
pub fn start(action: &Action) -> Result<Running> {
    crate::tui::ensure_root()?;
    let dir = Path::new("/var/log/tunewright");
    fs::create_dir_all(dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let log = dir.join(format!("upgrade-{stamp}-{}.log", std::process::id()));
    let mut out = fs::File::create(&log)?;
    if *action != Action::Refresh {
        // No backup, no upgrade.
        let saved = crate::ops::backup_before_upgrade()
            .context("the backup failed, so nothing was upgraded")?;
        writeln!(
            out,
            "Saved the package list and /etc to {}",
            saved.display()
        )?;
    }
    let mut command = Command::new("apt-get");
    command
        .args(arguments(action)?)
        .env("LC_ALL", "C")
        .env("DEBIAN_FRONTEND", "noninteractive")
        // needrestart only lists what needs a restart. Packages can still restart their own
        // services from their install scripts.
        .env("NEEDRESTART_MODE", "l")
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    // SAFETY: setsid is async-signal-safe and runs in the child before exec.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let child = command.spawn().context("could not start apt-get")?;
    Ok(Running { child, log })
}

/// The last lines of a log, for showing progress.
pub fn tail(log: &Path, lines: usize) -> String {
    let text = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

pub fn reboot_required() -> bool {
    Path::new("/var/run/reboot-required").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_lines_become_packages() {
        let text = "Reading package lists...\nInst libssl3 [3.0.13-0ubuntu3.4] (3.0.13-0ubuntu3.5 Ubuntu:24.04/noble-security [amd64])\nInst curl [8.5.0-2] (8.5.0-3 Ubuntu:24.04/noble-updates [amd64]) []\nInst linux-image-new (6.8.0-1 Debian-Security:13/stable-security [arm64])\nConf curl (8.5.0-3 Ubuntu:24.04/noble-updates [amd64])\n";
        let list = parse_simulation(text);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].name, "libssl3");
        assert_eq!(list[0].old, "3.0.13-0ubuntu3.4");
        assert_eq!(list[0].new, "3.0.13-0ubuntu3.5");
        assert!(list[0].security && !list[1].security && list[2].security);
        assert_eq!(list[2].old, "");
    }

    #[test]
    fn the_upgradable_list_is_read_without_a_simulation() {
        let text = "Listing...\napt/noble-updates,noble-security 2.8.4 amd64 [upgradable from: 2.7.14build2]\ncurl/noble-updates 8.5.0-3 amd64 [upgradable from: 8.5.0-2]\n";
        let list = parse_upgradable(text);
        assert_eq!(list.len(), 2);
        assert_eq!(
            (list[0].name.as_str(), list[0].old.as_str()),
            ("apt", "2.7.14build2")
        );
        assert!(list[0].security && !list[1].security);
    }

    #[test]
    fn selected_packages_cannot_inject_options_or_remove_anything() {
        let only = arguments(&Action::Only(vec!["curl".into(), "libc6:arm64".into()])).unwrap();
        assert!(only.contains(&"--only-upgrade".into()) && only.contains(&"--no-remove".into()));
        for bad in ["-y", "--purge", "curl;rm", "openssl-", "a b", ""] {
            assert!(
                arguments(&Action::Only(vec![bad.into()])).is_err(),
                "{bad:?}"
            );
        }
        assert!(arguments(&Action::Only(Vec::new())).is_err());
        let all = simulate_args(&Action::All).unwrap();
        assert!(all.contains(&"-s".into()) && !all.contains(&"-y".into()));
    }
}
