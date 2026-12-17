//! Automatic security updates in one step: install `unattended-upgrades` when it is missing and
//! switch the daily run on. Our settings are one file; it never reboots and never touches the
//! other files of apt.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{fs, path::Path, process::Command};

const CONF: &str = "/etc/apt/apt.conf.d/52hosttuner-autoupdates";
const MARK: &str = "// Written by HostTuner.";

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Status {
    pub installed: bool,
    /// Our file is in place.
    pub ours: bool,
    /// The daily run is on, by us or by whoever set the server up.
    pub active: bool,
    pub reboot_needed: bool,
}

pub fn config() -> String {
    format!(
        "{MARK}\nAPT::Periodic::Update-Package-Lists \"1\";\nAPT::Periodic::Unattended-Upgrade \"1\";\n"
    )
}

/// True when `apt-config dump` says both daily settings are 1.
pub fn active_from(dump: &str) -> bool {
    let on = |key: &str| {
        dump.lines()
            .any(|l| l.starts_with(key) && l.contains("\"1\""))
    };
    on("APT::Periodic::Update-Package-Lists") && on("APT::Periodic::Unattended-Upgrade")
}

pub fn status() -> Status {
    let dump = Command::new("apt-config")
        .arg("dump")
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    Status {
        installed: Path::new("/usr/bin/unattended-upgrade").exists(),
        ours: fs::read_to_string(CONF).is_ok_and(|t| t.contains(MARK)),
        active: active_from(&dump),
        reboot_needed: Path::new("/var/run/reboot-required").exists(),
    }
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let o = Command::new(program)
        .args(args)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .output()
        .with_context(|| format!("could not run {program}"))?;
    ensure!(
        o.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&o.stderr).trim()
    );
    Ok(())
}

pub fn enable() -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        Path::new("/usr/bin/apt-get").exists(),
        "This works on Debian and Ubuntu only"
    );
    if !Path::new("/usr/bin/unattended-upgrade").exists() {
        run(
            "apt-get",
            &[
                "install",
                "-y",
                "--no-install-recommends",
                "unattended-upgrades",
            ],
        )?;
    }
    ensure!(
        !Path::new(CONF).exists() || fs::read_to_string(CONF).is_ok_and(|t| t.contains(MARK)),
        "{CONF} is not ours; it was not touched"
    );
    fs::write(CONF, config())?;
    Ok("Security updates are installed every day by themselves. The server is never rebooted by this; a restart that an update asks for stays for you.".into())
}

pub fn disable() -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        fs::read_to_string(CONF).is_ok_and(|t| t.contains(MARK)),
        "There is no setting of HostTuner to remove"
    );
    fs::remove_file(CONF)?;
    Ok("Our setting was removed; the package itself stays installed.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_settings_must_be_on() {
        let on = "APT::Periodic::Update-Package-Lists \"1\";\nAPT::Periodic::Unattended-Upgrade \"1\";\n";
        assert!(active_from(on));
        assert!(!active_from("APT::Periodic::Update-Package-Lists \"1\";\n"));
        assert!(!active_from(&on.replace(
            "Unattended-Upgrade \"1\"",
            "Unattended-Upgrade \"0\""
        )));
        assert!(config().starts_with(MARK) && config().contains("Unattended-Upgrade \"1\""));
    }
}
