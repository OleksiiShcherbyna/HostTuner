//! Where the disk space went, what can be cleaned and how much it would free, whether the
//! disks report trouble, and what runs on a schedule (timers, cron, the usual backup tools).
//! Reading changes nothing. `clean` does one named cleanup, after a typed word.
use anyhow::{Result, ensure};
use serde::Serialize;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fs {
    pub mount: String,
    pub kind: String,
    pub size: u64,
    pub used: u64,
    pub percent: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dir {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cleanable {
    /// `apt-cache`, `journal`, `docker-images`, `docker-cache`.
    pub id: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Disk {
    pub filesystems: Vec<Fs>,
    pub big_dirs: Vec<Dir>,
    pub cleanable: Vec<Cleanable>,
    /// Kernels installed besides the running one, with what they take: apt removes them.
    pub old_kernels: Vec<(String, u64)>,
    pub smart: Vec<(String, String)>,
    pub schedules: Vec<String>,
    pub backup_tools: Vec<String>,
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `df -P -T -B1`: real file systems only.
pub fn parse_df(text: &str) -> Vec<Fs> {
    const SKIP: [&str; 9] = [
        "tmpfs", "devtmpfs", "overlay", "squashfs", "efivarfs", "ramfs", "proc", "sysfs", "devpts",
    ];
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 7 || SKIP.contains(&f[1]) {
                return None;
            }
            let mount = f[6..].join(" ");
            if mount.starts_with("/snap") || mount.starts_with("/var/lib/docker") {
                return None;
            }
            Some(Fs {
                kind: f[1].to_owned(),
                size: f[2].parse().ok()?,
                used: f[3].parse().ok()?,
                percent: f[5].trim_end_matches('%').parse().ok()?,
                mount,
            })
        })
        .collect()
}

/// "1.2GB", "340kB", "12.5MiB", "2G": bytes. Docker counts in thousands, journald in 1024s.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text.find(|c: char| c.is_ascii_alphabetic())?;
    let number: f64 = text[..split].trim().parse().ok()?;
    let unit = text[split..].trim();
    let factor: f64 = match unit {
        "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "K" | "KiB" => 1024.0,
        "M" | "MiB" => 1024.0 * 1024.0,
        "G" | "GiB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TiB" => 1024.0f64.powi(4),
        _ => return None,
    };
    Some((number * factor) as u64)
}

/// "Archived and active journals take up 1.2G in the file system."
pub fn parse_journal_usage(text: &str) -> Option<u64> {
    let rest = text.split("take up ").nth(1)?;
    parse_size(rest.split_whitespace().next()?)
}

/// `docker system df --format '{{json .}}'`: (type, size, reclaimable) in bytes.
pub fn parse_docker_df(text: &str) -> Vec<(String, u64, u64)> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| {
            let reclaim = v["Reclaimable"].as_str()?.split(' ').next()?;
            Some((
                v["Type"].as_str()?.to_owned(),
                parse_size(v["Size"].as_str()?)?,
                parse_size(reclaim).unwrap_or(0),
            ))
        })
        .collect()
}

/// Active lines of a crontab: not comments, not variable assignments.
pub fn parse_cron(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with('#')
                && l.chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit() || "*@".contains(c))
        })
        .map(str::to_owned)
        .collect()
}

pub const BACKUP_TOOLS: [&str; 6] = [
    "restic",
    "borg",
    "rsnapshot",
    "duplicity",
    "rclone",
    "kopia",
];

/// One level of one folder, at the lowest priority for the disk and the processor, never into
/// Docker's own storage, and for 15 seconds at most.
fn dir_sizes(path: &str) -> Vec<Dir> {
    run(
        "nice",
        &[
            "-n",
            "19",
            "ionice",
            "-c3",
            "timeout",
            "15",
            "du",
            "-x",
            "-d1",
            "-B1",
            "--exclude=/var/lib/docker",
            "--exclude=/var/lib/containerd",
            path,
        ],
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|l| {
        let (n, p) = l.split_once('\t')?;
        let bytes: u64 = n.parse().ok()?;
        (p != path).then(|| Dir {
            path: p.to_owned(),
            bytes,
        })
    })
    .collect()
}

fn old_kernels() -> Vec<(String, u64)> {
    let running = run("uname", &["-r"]).unwrap_or_default().trim().to_owned();
    let text = run(
        "dpkg-query",
        &[
            "-W",
            "-f",
            "${Package} ${Installed-Size} ${Status}\n",
            "linux-image-[0-9]*",
        ],
    )
    .unwrap_or_default();
    let mut all: Vec<(String, u64)> = text
        .lines()
        .filter(|l| l.ends_with("install ok installed"))
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            Some((f.next()?.to_owned(), f.next()?.parse::<u64>().ok()? * 1024))
        })
        .collect();
    all.retain(|(name, _)| !name.contains(&running));
    all.sort();
    // The newest one besides the running one stays as the fall-back.
    all.pop();
    all
}

/// `folders` adds the walk through the big folders: slow on a busy disk, so only on request.
pub fn read(folders: bool) -> Disk {
    let filesystems = parse_df(&run("df", &["-P", "-T", "-B1"]).unwrap_or_default());
    let mut dirs: Vec<Dir> = if folders {
        ["/var", "/home", "/opt", "/srv", "/root"]
            .iter()
            .flat_map(|p| dir_sizes(p))
            .collect()
    } else {
        Vec::new()
    };
    dirs.sort_by_key(|d| std::cmp::Reverse(d.bytes));
    dirs.truncate(14);

    let mut cleanable = Vec::new();
    if let Some(b) = run("du", &["-sb", "/var/cache/apt/archives"])
        .and_then(|t| t.split_whitespace().next()?.parse::<u64>().ok())
        .filter(|b| *b > 1_000_000)
    {
        cleanable.push(Cleanable {
            id: "apt-cache".into(),
            bytes: b,
        });
    }
    // The journal is trimmed to 200 MB; only what is above that counts.
    if let Some(b) = run("journalctl", &["--disk-usage"]).and_then(|t| parse_journal_usage(&t))
        && b > 200 * 1024 * 1024 + 1_000_000
    {
        cleanable.push(Cleanable {
            id: "journal".into(),
            bytes: b - 200 * 1024 * 1024,
        });
    }
    if let Some(df) = run("docker", &["system", "df", "--format", "{{json .}}"]) {
        for (kind, _, reclaim) in parse_docker_df(&df) {
            let id = match kind.as_str() {
                "Build Cache" => "docker-cache",
                _ => continue,
            };
            if reclaim > 1_000_000 {
                cleanable.push(Cleanable {
                    id: id.into(),
                    bytes: reclaim,
                });
            }
        }
        let dangling: u64 = run(
            "docker",
            &["images", "-f", "dangling=true", "--format", "{{.Size}}"],
        )
        .unwrap_or_default()
        .lines()
        .filter_map(parse_size)
        .sum();
        if dangling > 1_000_000 {
            cleanable.push(Cleanable {
                id: "docker-images".into(),
                bytes: dangling,
            });
        }
    }

    let mut smart = Vec::new();
    for dev in run("lsblk", &["-dn", "-o", "NAME,TYPE"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (n, t) = (f.next()?, f.next()?);
            (t == "disk").then(|| n.to_owned())
        })
    {
        if let Some(t) = run("smartctl", &["-H", &format!("/dev/{dev}")])
            && let Some(line) = t
                .lines()
                .find(|l| l.contains("overall-health") || l.contains("SMART Health Status"))
        {
            smart.push((dev, line.rsplit(':').next().unwrap_or("").trim().to_owned()));
        }
    }

    let mut schedules: Vec<String> = run(
        "systemctl",
        &["list-timers", "--all", "--no-pager", "--no-legend"],
    )
    .unwrap_or_default()
    .lines()
    .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
    .filter(|l| !l.is_empty())
    .map(|l| format!("timer: {l}"))
    .collect();
    let mut cron_files = vec!["/etc/crontab".to_owned()];
    for dir in ["/etc/cron.d", "/var/spool/cron/crontabs"] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            cron_files.extend(
                rd.filter_map(Result::ok)
                    .map(|e| e.path().to_string_lossy().into_owned()),
            );
        }
    }
    for file in cron_files {
        if let Ok(text) = std::fs::read_to_string(&file) {
            schedules.extend(parse_cron(&text).into_iter().map(|l| format!("cron: {l}")));
        }
    }
    schedules.truncate(60);
    let backup_tools = BACKUP_TOOLS
        .iter()
        .filter(|t| {
            ["/usr/bin", "/usr/local/bin", "/bin"]
                .iter()
                .any(|d| std::path::Path::new(d).join(t).is_file())
        })
        .map(|t| (*t).to_owned())
        .collect();
    Disk {
        filesystems,
        big_dirs: dirs,
        cleanable,
        old_kernels: old_kernels(),
        smart,
        schedules,
        backup_tools,
    }
}

pub const CLEANUPS: [&str; 4] = ["apt-cache", "journal", "docker-images", "docker-cache"];

/// One named cleanup. Each removes only what the system itself calls reclaimable.
pub fn clean(what: &str) -> Result<String> {
    ensure!(CLEANUPS.contains(&what), "Unknown cleanup");
    let (program, args): (&str, &[&str]) = match what {
        "apt-cache" => ("apt-get", &["clean"]),
        "journal" => ("journalctl", &["--vacuum-size=200M"]),
        "docker-images" => ("docker", &["image", "prune", "-f"]),
        _ => ("docker", &["builder", "prune", "-f"]),
    };
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_file_systems_are_listed() {
        let df = "Filesystem Type 1-blocks Used Available Capacity Mounted on\n/dev/vda1 ext4 100000 40000 60000 40% /\ntmpfs tmpfs 10 1 9 10% /run\n/dev/loop1 squashfs 1 1 0 100% /snap/core/1\n/dev/vdb ext4 500 450 50 90% /data disk\n";
        let fs = parse_df(df);
        assert_eq!(fs.len(), 2);
        assert_eq!((fs[0].mount.as_str(), fs[0].percent), ("/", 40));
        assert_eq!(fs[1].mount, "/data disk");
    }

    #[test]
    fn sizes_are_read_in_the_units_each_tool_uses() {
        assert_eq!(parse_size("1.5GB"), Some(1_500_000_000));
        assert_eq!(parse_size("2G"), Some(2 * 1024 * 1024 * 1024));
        assert_eq!(parse_size("340kB"), Some(340_000));
        assert_eq!(parse_size("12 MiB"), Some(12 * 1024 * 1024));
        assert_eq!(parse_size("lots"), None);
        assert_eq!(
            parse_journal_usage("Archived and active journals take up 1.2G in the file system."),
            Some((1.2 * 1024.0 * 1024.0 * 1024.0) as u64)
        );
        let d = parse_docker_df(
            "{\"Type\":\"Build Cache\",\"Size\":\"2.1GB\",\"Reclaimable\":\"2.1GB (100%)\"}\nbad\n",
        );
        assert_eq!(
            d,
            [("Build Cache".to_owned(), 2_100_000_000, 2_100_000_000)]
        );
    }

    #[test]
    fn a_crontab_gives_its_active_lines() {
        let t =
            "# m h\nSHELL=/bin/sh\n\n0 3 * * * root /usr/bin/restic backup /srv\n@daily  /bin/x\n";
        assert_eq!(
            parse_cron(t),
            [
                "0 3 * * * root /usr/bin/restic backup /srv",
                "@daily  /bin/x"
            ]
        );
    }

    #[test]
    fn only_named_cleanups_run() {
        assert!(clean("rm -rf /").is_err());
        assert!(clean("").is_err());
    }
}
