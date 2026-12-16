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
    /// New packages (and whatever they depend on).
    Install(Vec<String>),
    /// Programs and the dependencies nothing else needs, with their settings (`purge`).
    Remove(Vec<String>),
}

/// Packages the system or the way in to it depends on. A removal plan that touches one of
/// them is refused, however it came about.
pub const PROTECTED: [&str; 17] = [
    "sudo",
    "openssh-server",
    "openssh-client",
    "systemd",
    "systemd-sysv",
    "apt",
    "dpkg",
    "libc6",
    "bash",
    "coreutils",
    "netplan.io",
    "ubuntu-minimal",
    "ubuntu-server",
    "ubuntu-standard",
    "cloud-init",
    "grub-pc",
    "grub-efi-amd64",
];

/// The part of a removal plan that must not be done: protected packages, kernels.
pub fn protected_in(plan: &[Package]) -> Vec<String> {
    plan.iter()
        .map(|p| p.name.clone())
        .filter(|n| {
            PROTECTED.contains(&n.as_str())
                || n.starts_with("linux-image-")
                || n.starts_with("linux-base")
        })
        .collect()
}

/// `Remv name [version]` and `Purg name [version]` lines of `apt-get -s purge`.
pub fn parse_removals(text: &str) -> Vec<Package> {
    let mut seen = std::collections::BTreeSet::new();
    text.lines()
        .filter_map(|line| {
            let rest = line
                .strip_prefix("Remv ")
                .or_else(|| line.strip_prefix("Purg "))?;
            let (name, rest) = rest.split_once(' ').unwrap_or((rest, ""));
            let old = rest
                .strip_prefix('[')
                .and_then(|r| r.split_once(']'))
                .map_or("", |(old, _)| old);
            seen.insert(name.to_owned()).then(|| Package {
                name: name.to_owned(),
                old: old.to_owned(),
                new: String::new(),
                security: false,
            })
        })
        .collect()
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
    // Progress as machine-readable lines in the output.
    const STATUS: [&str; 2] = ["-o", "APT::Status-Fd=1"];
    let mut args: Vec<String> = KEEP.iter().map(|s| (*s).to_owned()).collect();
    let words: &[&str] = match action {
        // One broken third-party repository must not make the whole refresh fail; what could
        // not be read is named afterwards (`unread_repositories`).
        Action::Refresh => &["update"],
        // New packages may come in (a new kernel is one); nothing is ever removed.
        Action::All => &["upgrade", "--with-new-pkgs", "--no-remove", "-y"],
        Action::Only(_) => &["install", "--only-upgrade", "--no-remove", "-y"],
        Action::Install(_) => &["install", "--no-remove", "-y"],
        // Never `--auto-remove`: it sweeps out every package on the server that looks unused,
        // old kernels included. The list is worked out first and only that is removed.
        Action::Remove(_) => &["-o", "APT::Get::AutomaticRemove=false", "purge", "-y"],
    };
    args.extend(STATUS.iter().map(|s| (*s).to_owned()));
    args.extend(words.iter().map(|s| (*s).to_owned()));
    if let Action::Only(names) | Action::Install(names) | Action::Remove(names) = action {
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

/// Of all that apt would take with `--auto-remove`, what goes because of this removal: the
/// programs themselves and what needs them (`direct`), and what only became unused now. What
/// was unused already (`before`) stays.
fn own_removals(direct: &[Package], with_unused: Vec<Package>, before: &[Package]) -> Vec<Package> {
    let named = |list: &[Package], name: &str| list.iter().any(|p| p.name == name);
    with_unused
        .into_iter()
        .filter(|p| named(direct, &p.name) || !named(before, &p.name))
        .collect()
}

fn simulated_removals(args: &[String]) -> Result<Vec<Package>> {
    let out = Command::new("apt-get")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .context("apt-get is not available")?;
    anyhow::ensure!(
        out.status.success(),
        "apt-get could not work out the removal: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(parse_removals(&String::from_utf8_lossy(&out.stdout)))
}

fn removal_plan(action: &Action) -> Result<Vec<Package>> {
    let plain = simulate_args(action)?;
    let mut sweeping = plain.clone();
    sweeping.push("--auto-remove".into());
    let unused = ["-s".to_owned(), "autoremove".into(), "--purge".into()];
    // Three dry runs that only read: side by side they take as long as one.
    std::thread::scope(|scope| {
        let direct = scope.spawn(|| simulated_removals(&plain));
        let with_unused = scope.spawn(|| simulated_removals(&sweeping));
        let before = simulated_removals(&unused)?;
        let joined = |r: std::thread::Result<Result<Vec<Package>>>| {
            r.map_err(|_| anyhow::anyhow!("the dry run failed"))?
        };
        Ok(own_removals(
            &joined(direct.join())?,
            joined(with_unused.join())?,
            &before,
        ))
    })
}

/// The repositories `apt-get update` could not read, from its output: address and reason.
pub fn unread_repositories(log: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in log.lines() {
        let Some(rest) = line.strip_prefix("W: Failed to fetch ") else {
            continue;
        };
        let (url, reason) = rest.split_once("  ").unwrap_or((rest, ""));
        let why = if reason.contains("NO_PUBKEY") || reason.contains("EXPKEYSIG") {
            "its signing key on this server is missing or out of date"
        } else {
            reason.trim()
        };
        let entry = format!("{url}: {why}");
        if !found.contains(&entry) {
            found.push(entry);
        }
    }
    found
}

/// What the action would install, without changing anything. Works without root.
pub fn simulate(action: &Action) -> Result<Vec<Package>> {
    // apt cannot plan for a snap, or for a repository that is not connected yet: show what
    // was asked for.
    if let Action::Install(names) = action
        && (!crate::software::needed(names).is_empty()
            || names.iter().any(|n| crate::software::is_snap(n)))
    {
        arguments(action)?;
        return Ok(names
            .iter()
            .map(|name| Package {
                name: name.clone(),
                old: String::new(),
                new: "(latest)".into(),
                security: false,
            })
            .collect());
    }
    if matches!(action, Action::Remove(_)) {
        return removal_plan(action);
    }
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
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(parse_simulation(&text))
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
    if matches!(action, Action::All | Action::Only(_) | Action::Remove(_)) {
        // No backup, no upgrade.
        let saved = crate::ops::backup_before_upgrade()
            .context("the backup failed, so nothing was upgraded")?;
        writeln!(
            out,
            "Saved the package list and /etc to {}",
            saved.display()
        )?;
    }
    let mut program = "apt-get";
    let mut args = arguments(action)?;
    if let Action::Remove(names) = action {
        let (snaps, packages): (Vec<String>, Vec<String>) = names
            .iter()
            .cloned()
            .partition(|n| crate::software::is_snap(n));
        if !snaps.is_empty() {
            let mut remove = vec!["remove".to_owned(), "--purge".to_owned()];
            remove.extend(snaps);
            if packages.is_empty() {
                (program, args) = ("snap", remove);
            } else {
                let status = Command::new("snap")
                    .args(&remove)
                    .stdin(Stdio::null())
                    .stdout(out.try_clone()?)
                    .stderr(out.try_clone()?)
                    .status()
                    .context("could not start snap")?;
                anyhow::ensure!(status.success(), "snap could not remove; see the log");
                args = arguments(&Action::Remove(packages.clone()))?;
            }
        }
        if !packages.is_empty() {
            let plan = removal_plan(&Action::Remove(packages))?;
            let protected = protected_in(&plan);
            anyhow::ensure!(
                protected.is_empty(),
                "Refused: this would also remove {}",
                protected.join(", ")
            );
            let all = plan.into_iter().map(|p| p.name).collect();
            args = arguments(&Action::Remove(all))?;
        }
    }
    if let Action::Install(names) = action {
        let (snaps, packages): (Vec<String>, Vec<String>) = names
            .iter()
            .cloned()
            .partition(|n| crate::software::is_snap(n));
        if !snaps.is_empty() {
            let mut install = vec!["install".to_owned(), "--classic".to_owned()];
            install.extend(snaps);
            if packages.is_empty() {
                (program, args) = ("snap", install);
            } else {
                // The snap first, then apt in the background as usual.
                let status = Command::new("snap")
                    .args(&install)
                    .stdin(Stdio::null())
                    .stdout(out.try_clone()?)
                    .stderr(out.try_clone()?)
                    .status()
                    .context("could not start snap")?;
                anyhow::ensure!(status.success(), "snap could not install; see the log");
                args = arguments(&Action::Install(packages.clone()))?;
            }
        }
        if !packages.is_empty() {
            crate::software::connect(&packages, &mut out)?;
        }
    }
    let mut command = Command::new(program);
    command
        .args(args)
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
    let child = command
        .spawn()
        .with_context(|| format!("could not start {program}"))?;
    Ok(Running { child, log })
}

/// Share done and what apt is doing, from the status lines in a log. Downloading counts as
/// the first third, installing as the rest.
pub fn progress(log: &str) -> Option<(f64, String)> {
    let mut downloaded = false;
    let mut last = None;
    for line in log.lines() {
        let mut fields = line.splitn(4, ':');
        let kind = fields.next()?;
        if !matches!(kind, "dlstatus" | "pmstatus") {
            continue;
        }
        let (Some(_), Some(percent), Some(text)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(percent) = percent.parse::<f64>() else {
            continue;
        };
        let share = (percent / 100.0).clamp(0.0, 1.0);
        downloaded |= kind == "dlstatus";
        last = Some(match kind {
            "dlstatus" => (share / 3.0, text.to_owned()),
            _ if downloaded => (1.0 / 3.0 + share * 2.0 / 3.0, text.to_owned()),
            _ => (share, text.to_owned()),
        });
    }
    last
}

/// The last lines of a log, for showing progress.
pub fn tail(log: &Path, lines: usize) -> String {
    let text = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let all: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with("pmstatus:") && !l.starts_with("dlstatus:"))
        .collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

pub fn reboot_required() -> bool {
    Path::new("/var/run/reboot-required").exists()
}

#[cfg(test)]
mod tests {
    #[test]
    fn removal_plans_list_every_package_once_and_refuse_the_system() {
        let text = "Remv nginx [1.24] [ubuntu]\nPurg nginx [1.24]\nRemv nginx-common [1.24]\nRemv sudo [1.9]\n";
        let plan = parse_removals(text);
        assert_eq!(
            plan.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["nginx", "nginx-common", "sudo"]
        );
        assert_eq!(protected_in(&plan), ["sudo"]);
        let kernel = parse_removals("Remv linux-image-6.8.0-1-generic [6.8]\n");
        assert_eq!(protected_in(&kernel).len(), 1);
        let args = arguments(&Action::Remove(vec!["nginx".into()])).unwrap();
        assert!(args.contains(&"purge".to_owned()) && !args.contains(&"--auto-remove".to_owned()));
        // An old kernel that was already unused is not part of removing mc.
        let p = |names: &str| {
            parse_removals(
                &names
                    .split_whitespace()
                    .map(|n| format!("Remv {n} [1]\n"))
                    .collect::<String>(),
            )
        };
        let own = own_removals(
            &p("mc"),
            p("mc mc-data linux-image-6.8.0-1-generic"),
            &p("linux-image-6.8.0-1-generic"),
        );
        assert_eq!(own, p("mc mc-data"));
        assert_eq!(
            unread_repositories(
                "W: Failed to fetch https://x.example/InRelease  The following signatures couldn't be verified: NO_PUBKEY AB\n"
            ),
            [
                "https://x.example/InRelease: its signing key on this server is missing or out of date"
            ]
        );
        assert!(!args.contains(&"--no-remove".to_owned()));
        assert!(arguments(&Action::Remove(vec!["--force".into()])).is_err());
    }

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
    fn progress_follows_download_then_install() {
        assert_eq!(progress("Reading package lists..."), None);
        let log = "dlstatus:1:50.0:Retrieving file 1 of 2\n";
        assert!((progress(log).unwrap().0 - 1.0 / 6.0).abs() < 1e-9);
        let log =
            "dlstatus:2:100:Retrieving\nGet:1 ...\npmstatus:mc:50.0000:Unpacking mc (amd64)\n";
        let (share, text) = progress(log).unwrap();
        assert!((share - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(text, "Unpacking mc (amd64)");
        let install = arguments(&Action::Install(vec!["mc".into()])).unwrap();
        assert!(
            install.contains(&"--no-remove".into()) && !install.contains(&"--only-upgrade".into())
        );
        assert!(arguments(&Action::Install(vec!["--purge".into()])).is_err());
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
