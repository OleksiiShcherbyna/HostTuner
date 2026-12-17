//! fail2ban for SSH: install it, switch the `sshd` jail on with sensible limits, show who is
//! banned and let one address out. Our settings are one file, `jail.d/hosttuner.local`.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{fs, net::IpAddr, process::Command};

const CONF: &str = "/etc/fail2ban/jail.d/hosttuner.local";
const MARK: &str = "# Written by HostTuner.";

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Status {
    pub installed: bool,
    pub running: bool,
    /// Our settings are in place.
    pub ours: bool,
    pub banned: Vec<String>,
    pub total_banned: u32,
    pub total_failed: u32,
}

/// The settings of the sshd jail: five failures in ten minutes ban an address for an hour.
pub fn config(port: u16) -> String {
    format!(
        "{MARK}\n[DEFAULT]\nbantime = 1h\nfindtime = 10m\nmaxretry = 5\n\n[sshd]\nenabled = true\nport = {port}\nbackend = systemd\n"
    )
}

/// `fail2ban-client status sshd`.
pub fn parse_jail(text: &str) -> (Vec<String>, u32, u32) {
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.split_once(key).map(|(_, v)| v.trim().to_owned()))
            .unwrap_or_default()
    };
    let banned: Vec<String> = value("Banned IP list:")
        .split_whitespace()
        .filter(|a| a.parse::<IpAddr>().is_ok())
        .map(str::to_owned)
        .collect();
    let number = |key: &str| value(key).parse().unwrap_or(0);
    (banned, number("Total banned:"), number("Total failed:"))
}

fn out(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

pub fn status() -> Status {
    let installed = out("sh", &["-c", "command -v fail2ban-client"]).is_some();
    let running = installed
        && out("systemctl", &["is-active", "fail2ban"]).is_some_and(|t| t.trim() == "active");
    let jail = if running {
        out("fail2ban-client", &["status", "sshd"]).unwrap_or_default()
    } else {
        String::new()
    };
    let (banned, total_banned, total_failed) = parse_jail(&jail);
    Status {
        installed,
        running,
        ours: fs::read_to_string(CONF).is_ok_and(|t| t.contains(MARK)),
        banned,
        total_banned,
        total_failed,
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

/// Installs fail2ban when it is missing and switches the sshd jail on.
pub fn enable() -> Result<String> {
    crate::tui::ensure_root()?;
    if out("sh", &["-c", "command -v fail2ban-client"]).is_none() {
        run(
            "apt-get",
            &["install", "-y", "--no-install-recommends", "fail2ban"],
        )?;
    }
    ensure!(
        !std::path::Path::new(CONF).exists()
            || fs::read_to_string(CONF).is_ok_and(|t| t.contains(MARK)),
        "{CONF} is not ours; it was not touched"
    );
    fs::create_dir_all("/etc/fail2ban/jail.d")?;
    fs::write(CONF, config(crate::access::ssh_port()))?;
    run("systemctl", &["enable", "--now", "fail2ban"])?;
    run("systemctl", &["restart", "fail2ban"])?;
    Ok("fail2ban guards SSH: five failures in ten minutes ban an address for an hour.".into())
}

/// Takes our settings away; the program itself stays installed.
pub fn disable() -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        fs::read_to_string(CONF).is_ok_and(|t| t.contains(MARK)),
        "There are no settings of HostTuner to remove"
    );
    fs::remove_file(CONF)?;
    run("systemctl", &["restart", "fail2ban"])?;
    Ok("The settings of HostTuner were removed; fail2ban itself is still installed.".into())
}

/// Lets one address out of the sshd jail.
pub fn unban(address: &str) -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        address.parse::<IpAddr>().is_ok(),
        "That is not an IP address"
    );
    run("fail2ban-client", &["set", "sshd", "unbanip", address])?;
    Ok(format!("{address} is allowed again."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_jail_is_read_and_the_config_is_ours() {
        let t = "Status for the jail: sshd\n|- Filter\n|  |- Currently failed:\t2\n|  |- Total failed:\t41\n`- Actions\n   |- Currently banned:\t2\n   |- Total banned:\t9\n   `- Banned IP list:\t203.0.113.5 2001:db8::1 junk\n";
        let (banned, total, failed) = parse_jail(t);
        assert_eq!(banned, ["203.0.113.5", "2001:db8::1"]);
        assert_eq!((total, failed), (9, 41));
        let c = config(2222);
        assert!(c.starts_with(MARK) && c.contains("port = 2222") && c.contains("maxretry = 5"));
    }
}
