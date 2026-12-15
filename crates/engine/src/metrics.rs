//! One reading of the server's own counters, for the graphs of the client. Everything comes from
//! `/proc` and `df`; nothing is changed and nothing stays running. The client reads it again every
//! few seconds and draws the difference.
use serde::Serialize;
use std::{fs, process::Command};

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Cpu {
    pub total: u64,
    /// Idle and waiting for the disk.
    pub idle: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Memory {
    pub total_kib: u64,
    pub available_kib: u64,
    pub swap_total_kib: u64,
    pub swap_free_kib: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mount {
    pub mount: String,
    pub total: u64,
    pub used: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Bytes {
    pub read: u64,
    pub write: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    /// Seconds since the server started: the clock the rates are computed against.
    pub uptime: f64,
    pub cpus: usize,
    pub cpu: Cpu,
    pub memory: Memory,
    pub load: [f64; 3],
    pub mounts: Vec<Mount>,
    /// Whole disks only, bytes since the start.
    pub disk: Bytes,
    /// Real interfaces only, bytes since the start: `read` is received, `write` is sent.
    pub net: Bytes,
    pub tcp_established: u64,
}

pub fn parse_stat(text: &str) -> Cpu {
    let Some(line) = text.lines().find(|l| l.starts_with("cpu ")) else {
        return Cpu::default();
    };
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    // user nice system idle iowait irq softirq steal
    let total = v.iter().take(8).sum();
    let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
    Cpu { total, idle }
}

pub fn cpu_count(text: &str) -> usize {
    text.lines()
        .filter(|l| {
            l.strip_prefix("cpu")
                .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        })
        .count()
}

pub fn parse_meminfo(text: &str) -> Memory {
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|r| r.split_whitespace().next()?.parse().ok())
            .unwrap_or(0)
    };
    Memory {
        total_kib: get("MemTotal"),
        available_kib: get("MemAvailable"),
        swap_total_kib: get("SwapTotal"),
        swap_free_kib: get("SwapFree"),
    }
}

pub fn parse_loadavg(text: &str) -> [f64; 3] {
    let mut it = text.split_whitespace().map(|x| x.parse().unwrap_or(0.0));
    [
        it.next().unwrap_or(0.0),
        it.next().unwrap_or(0.0),
        it.next().unwrap_or(0.0),
    ]
}

/// Container and virtual interfaces would count the same traffic twice.
fn real_interface(name: &str) -> bool {
    !(name == "lo"
        || [
            "veth", "docker", "br-", "virbr", "cni", "flannel", "cali", "tun", "tap",
        ]
        .iter()
        .any(|p| name.starts_with(p)))
}

pub fn parse_net_dev(text: &str) -> Bytes {
    let mut out = Bytes::default();
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if !real_interface(name.trim()) {
            continue;
        }
        let v: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        out.read += v.first().copied().unwrap_or(0);
        out.write += v.get(8).copied().unwrap_or(0);
    }
    out
}

fn whole_disk(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if let Some(rest) = name.strip_prefix("nvme") {
        // nvme0n1 is a disk, nvme0n1p1 a partition.
        return rest
            .split_once('n')
            .is_some_and(|(a, b)| digits(a) && digits(b));
    }
    if let Some(rest) = name.strip_prefix("mmcblk") {
        return digits(rest);
    }
    ["sd", "vd", "xvd", "hd"].iter().any(|p| {
        name.strip_prefix(p)
            .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_lowercase()))
    })
}

pub fn parse_diskstats(text: &str) -> Bytes {
    let mut out = Bytes::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 10 || !whole_disk(f[2]) {
            continue;
        }
        // Sectors are always 512 bytes here.
        out.read += f[5].parse::<u64>().unwrap_or(0) * 512;
        out.write += f[9].parse::<u64>().unwrap_or(0) * 512;
    }
    out
}

pub fn parse_df(text: &str) -> Vec<Mount> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 {
            continue;
        }
        let (Ok(total), Ok(used)) = (f[1].parse::<u64>(), f[2].parse::<u64>()) else {
            continue;
        };
        // The same disk mounted for containers again and again shows once.
        if total == 0 || seen.contains(&f[0]) || f[5].starts_with("/var/lib/docker") {
            continue;
        }
        seen.push(f[0]);
        out.push(Mount {
            mount: f[5].to_owned(),
            total,
            used,
        });
    }
    out
}

/// Connections in the state ESTABLISHED, from both address families.
pub fn count_established(tcp: &str) -> u64 {
    tcp.lines()
        .skip(1)
        .filter(|l| l.split_whitespace().nth(3) == Some("01"))
        .count() as u64
}

pub fn read() -> Snapshot {
    let file = |p: &str| fs::read_to_string(p).unwrap_or_default();
    let stat = file("/proc/stat");
    let df = Command::new("df")
        .args([
            "-P", "-B1", "-x", "tmpfs", "-x", "devtmpfs", "-x", "squashfs", "-x", "overlay",
        ])
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    Snapshot {
        uptime: file("/proc/uptime")
            .split_whitespace()
            .next()
            .and_then(|x| x.parse().ok())
            .unwrap_or(0.0),
        cpus: cpu_count(&stat),
        cpu: parse_stat(&stat),
        memory: parse_meminfo(&file("/proc/meminfo")),
        load: parse_loadavg(&file("/proc/loadavg")),
        mounts: parse_df(&df),
        disk: parse_diskstats(&file("/proc/diskstats")),
        net: parse_net_dev(&file("/proc/net/dev")),
        tcp_established: count_established(&file("/proc/net/tcp"))
            + count_established(&file("/proc/net/tcp6")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_time_adds_the_first_eight_fields_and_counts_waiting_as_idle() {
        let text = "cpu  100 10 50 800 40 5 5 0 0 0\ncpu0 50 5 25 400 20 2 3 0 0 0\ncpu1 50 5 25 400 20 3 2 0 0 0\n";
        assert_eq!(
            parse_stat(text),
            Cpu {
                total: 1010,
                idle: 840
            }
        );
        assert_eq!(cpu_count(text), 2);
        assert_eq!(parse_stat(""), Cpu::default());
    }

    #[test]
    fn memory_and_load_are_read_by_name() {
        let m = parse_meminfo(
            "MemTotal:       16000 kB\nMemFree: 100 kB\nMemAvailable:    9000 kB\nSwapTotal: 2000 kB\nSwapFree: 1500 kB\n",
        );
        assert_eq!(m.total_kib, 16000);
        assert_eq!(m.available_kib, 9000);
        assert_eq!(m.swap_free_kib, 1500);
        assert_eq!(
            parse_loadavg("0.52 0.40 0.31 1/300 1234\n"),
            [0.52, 0.40, 0.31]
        );
    }

    #[test]
    fn traffic_counts_real_interfaces_only() {
        let text = "Inter-|   Receive                            |  Transmit\n face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n    lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\n  eth0: 1000 5 0 0 0 0 0 0 400 3 0 0 0 0 0 0\nveth12: 77 1 0 0 0 0 0 0 88 1 0 0 0 0 0 0\ndocker0: 5 1 0 0 0 0 0 0 5 1 0 0 0 0 0 0\n";
        assert_eq!(
            parse_net_dev(text),
            Bytes {
                read: 1000,
                write: 400
            }
        );
    }

    #[test]
    fn disk_traffic_counts_whole_disks_and_not_their_partitions() {
        let text = "   8 0 sda 10 0 100 0 20 0 200 0 0 0 0\n   8 1 sda1 5 0 50 0 10 0 100 0 0 0 0\n 259 0 nvme0n1 1 0 10 0 2 0 20 0 0 0 0\n 259 1 nvme0n1p1 1 0 10 0 2 0 20 0 0 0 0\n   7 0 loop0 1 0 10 0 2 0 20 0 0 0 0\n";
        // sda: read 100 sectors, write 200. nvme0n1: 10 and 20.
        assert_eq!(
            parse_diskstats(text),
            Bytes {
                read: 110 * 512,
                write: 220 * 512
            }
        );
        assert!(whole_disk("vda") && whole_disk("mmcblk0") && !whole_disk("mmcblk0p1"));
        assert!(!whole_disk("dm-0") && !whole_disk("sda1"));
    }

    #[test]
    fn disk_space_lists_each_disk_once_and_skips_container_layers() {
        let text = "Filesystem 1-blocks Used Available Capacity Mounted on\n/dev/sda1 1000 400 600 40% /\n/dev/sda1 1000 400 600 40% /var/lib/docker/x\n/dev/sdb1 2000 100 1900 5% /data\nnone 0 0 0 - /sys\n";
        let m = parse_df(text);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].mount, "/");
        assert_eq!(m[1].used, 100);
    }

    #[test]
    fn established_connections_are_counted_by_state() {
        let text = "  sl  local_address rem_address   st\n   0: 0100007F:1F90 0100007F:D8A0 01 0:0\n   1: 00000000:0016 00000000:0000 0A 0:0\n   2: 0100007F:D8A0 0100007F:1F90 01 0:0\n";
        assert_eq!(count_established(text), 2);
    }
}
