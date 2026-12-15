//! Reading the system journal for the client: the last lines, by level, period and service.
//! Read-only. The values become arguments of `journalctl` one by one; no shell is involved.
use anyhow::{Context, Result, ensure};
use std::process::{Command, Stdio};

pub const PRIORITIES: [&str; 3] = ["err", "warning", "info"];
pub const PERIODS: [&str; 4] = ["15m", "1h", "1d", "7d"];

fn since(period: &str) -> Option<&'static str> {
    Some(match period {
        "15m" => "15 minutes ago",
        "1h" => "1 hour ago",
        "1d" => "1 day ago",
        "7d" => "7 days ago",
        _ => return None,
    })
}

/// A service name as systemd writes it; nothing that could be read as an option.
pub fn valid_unit(unit: &str) -> bool {
    !unit.is_empty()
        && unit.len() <= 200
        && !unit.starts_with('-')
        && unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._:-\\".contains(c))
}

pub fn arguments(
    priority: &str,
    period: &str,
    lines: u32,
    unit: Option<&str>,
) -> Result<Vec<String>> {
    ensure!(PRIORITIES.contains(&priority), "Unknown level");
    let since = since(period).context("Unknown period")?;
    let mut args: Vec<String> = [
        "--no-pager",
        "--reverse",
        "-o",
        "short-iso",
        "-p",
        priority,
        "--since",
        since,
        "-n",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    args.push(lines.clamp(20, 1000).to_string());
    if let Some(unit) = unit.filter(|u| !u.is_empty()) {
        ensure!(valid_unit(unit), "Unexpected service name");
        args.push("-u".into());
        args.push(unit.to_owned());
    }
    Ok(args)
}

/// Newest first.
pub fn read(priority: &str, period: &str, lines: u32, unit: Option<&str>) -> Result<Vec<String>> {
    let args = arguments(priority, period, lines, unit)?;
    let out = Command::new("journalctl")
        .args(&args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .context("journalctl is not available")?;
    ensure!(
        out.status.success(),
        "journalctl failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with("-- "))
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_built_from_checked_words_only() {
        let a = arguments("err", "1h", 99999, Some("nginx.service")).unwrap();
        assert_eq!(a[5], "err");
        assert_eq!(a[7], "1 hour ago");
        assert_eq!(a[9], "1000");
        assert_eq!(a[10..], ["-u", "nginx.service"]);
        assert!(arguments("debug", "1h", 100, None).is_err());
        assert!(arguments("err", "forever", 100, None).is_err());
        for bad in ["--all", "a b", "x;y", "$(x)", "-u"] {
            assert!(arguments("err", "1h", 100, Some(bad)).is_err(), "{bad}");
        }
        // No service means the whole system.
        assert!(
            !arguments("info", "7d", 5, Some(""))
                .unwrap()
                .contains(&"-u".into())
        );
        assert_eq!(arguments("info", "7d", 5, None).unwrap()[9], "20");
    }
}
