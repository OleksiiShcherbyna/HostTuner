//! Swap: what there is, a swap file made by HostTuner, and taking it away again. Only the file
//! `/swapfile.hosttuner` is ever created or removed; other swap is shown and left alone.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

pub const FILE: &str = "/swapfile.hosttuner";
const MARK: &str = "# HostTuner swap";
const MAX_MIB: u64 = 16 * 1024;
const MIN_MIB: u64 = 256;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Area {
    pub name: String,
    pub size_mib: u64,
    pub used_mib: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub areas: Vec<Area>,
    pub memory_mib: u64,
    pub swappiness: Option<u32>,
    /// A file made here exists.
    pub ours: bool,
    /// Free space on the disk that holds the file.
    pub free_mib: Option<u64>,
    /// A size worth suggesting for this memory.
    pub suggested_mib: u64,
}

/// `/proc/swaps`: name, type, size and used in KiB.
pub fn parse_swaps(text: &str) -> Vec<Area> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 4).then(|| Area {
                name: f[0].to_owned(),
                size_mib: f[2].parse::<u64>().unwrap_or(0) / 1024,
                used_mib: f[3].parse::<u64>().unwrap_or(0) / 1024,
            })
        })
        .collect()
}

/// The usual advice: as much as memory up to 2 GiB, then half of it, never above 8 GiB.
pub fn suggest(memory_mib: u64) -> u64 {
    let s = if memory_mib <= 2048 {
        memory_mib
    } else {
        memory_mib / 2
    };
    s.clamp(MIN_MIB, 8192).next_multiple_of(256)
}

/// `/etc/fstab` with our line added; nothing else touched.
pub fn with_line(fstab: &str) -> String {
    let mut text = without_line(fstab);
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("{FILE} none swap sw 0 0 {MARK}\n"));
    text
}

/// `/etc/fstab` without our line.
pub fn without_line(fstab: &str) -> String {
    let mut out: String = fstab
        .lines()
        .filter(|l| !l.contains(MARK))
        .collect::<Vec<_>>()
        .join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

fn memory_mib() -> u64 {
    fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("MemTotal:"))?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .map_or(0, |k| k / 1024)
}

fn free_mib() -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(Path::new("/").as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0)
        .then(|| (st.f_bavail as u64).saturating_mul(st.f_frsize as u64) / (1024 * 1024))
}

pub fn status() -> Status {
    let memory = memory_mib();
    Status {
        areas: parse_swaps(&fs::read_to_string("/proc/swaps").unwrap_or_default()),
        memory_mib: memory,
        swappiness: fs::read_to_string("/proc/sys/vm/swappiness")
            .ok()
            .and_then(|t| t.trim().parse().ok()),
        ours: Path::new(FILE).exists(),
        free_mib: free_mib(),
        suggested_mib: suggest(memory),
    }
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .with_context(|| format!("could not run {program}"))?;
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

/// Makes the swap file, switches it on and keeps it across reboots.
pub fn create(mib: u64) -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        (MIN_MIB..=MAX_MIB).contains(&mib),
        "The size is from {MIN_MIB} MiB to {MAX_MIB} MiB"
    );
    ensure!(!Path::new(FILE).exists(), "{FILE} is already there");
    ensure!(
        parse_swaps(&fs::read_to_string("/proc/swaps")?).is_empty(),
        "The server already has swap; remove it first if you want another"
    );
    let free = free_mib().context("could not read the free space")?;
    ensure!(
        free >= mib + 1024,
        "{free} MiB are free; {} MiB are needed (the file and 1 GiB to spare)",
        mib + 1024
    );
    let fstype = Command::new("stat")
        .args(["-f", "-c", "%T", "/"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    if matches!(fstype.as_str(), "btrfs" | "zfs") {
        bail!("A swap file on {fstype} needs special care; make it by hand");
    }
    let size = format!("{mib}M");
    // `dd` rather than `fallocate`: a file with holes cannot be swap on some file systems.
    let made = run(
        "dd",
        &[
            "if=/dev/zero",
            &format!("of={FILE}"),
            "bs=1M",
            &format!("count={mib}"),
            "status=none",
        ],
    );
    if let Err(e) = made {
        let _ = fs::remove_file(FILE);
        return Err(e);
    }
    fs::set_permissions(FILE, fs::Permissions::from_mode(0o600))?;
    let steps = run("mkswap", &[FILE]).and_then(|()| run("swapon", &[FILE]));
    if let Err(e) = steps {
        let _ = fs::remove_file(FILE);
        return Err(e);
    }
    let fstab = fs::read_to_string("/etc/fstab").unwrap_or_default();
    fs::copy("/etc/fstab", "/etc/fstab.hosttuner.bak").ok();
    fs::write("/etc/fstab", with_line(&fstab))?;
    Ok(format!(
        "Swap of {size} is on and stays after a reboot ({FILE})."
    ))
}

/// Switches the file off, removes it and its line.
pub fn remove() -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        Path::new(FILE).exists(),
        "There is no swap file made by HostTuner"
    );
    run("swapoff", &[FILE])?;
    let fstab = fs::read_to_string("/etc/fstab").unwrap_or_default();
    fs::write("/etc/fstab", without_line(&fstab))?;
    fs::remove_file(FILE)?;
    Ok("The swap file was switched off and removed.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_are_read_and_sizes_suggested() {
        let t = "Filename Type Size Used Priority\n/swapfile file 2097148 1024 -2\n";
        assert_eq!(
            parse_swaps(t),
            vec![Area {
                name: "/swapfile".into(),
                size_mib: 2047,
                used_mib: 1
            }]
        );
        assert!(parse_swaps("Filename Type Size Used Priority\n").is_empty());
        assert_eq!(suggest(1024), 1024);
        assert_eq!(suggest(4096), 2048);
        assert_eq!(suggest(64 * 1024), 8192);
        assert_eq!(suggest(100), 256);
    }

    #[test]
    fn only_our_line_is_added_and_removed() {
        let fstab = "UUID=a / ext4 defaults 0 1\n/swap.img none swap sw 0 0\n";
        let added = with_line(fstab);
        assert!(added.starts_with(fstab) && added.contains(FILE));
        assert_eq!(with_line(&added), added, "twice makes one line");
        assert_eq!(without_line(&added), fstab);
        assert_eq!(without_line(fstab), fstab);
    }
}
