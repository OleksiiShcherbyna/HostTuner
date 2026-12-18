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

/// A node of the network picture: an interface of the server or a container, bytes since the
/// start (`rx` received, `tx` sent).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Link {
    pub name: String,
    /// `physical`, `bridge`, `virtual` or `container`.
    pub kind: String,
    pub up: bool,
    pub rx: u64,
    pub tx: u64,
    /// For a container the docker network it sits on (`bridge`, `host`, a custom one).
    pub network: String,
    /// For a container: the image, when it started, every network with its address, the
    /// published ports and the Compose project. Empty for an interface.
    pub image: String,
    pub started: String,
    pub networks: Vec<(String, String)>,
    pub ports: String,
    pub project: String,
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
    /// Every interface that carries something, and the running containers.
    pub links: Vec<Link>,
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

/// Every interface line of `/proc/net/dev`: name, received, sent.
pub fn parse_net_all(text: &str) -> Vec<(String, u64, u64)> {
    text.lines()
        .skip(2)
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let v: Vec<u64> = rest
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            Some((name.trim().to_owned(), *v.first()?, *v.get(8)?))
        })
        .collect()
}

/// What an interface is, from its name and what `/sys/class/net/<name>` holds.
pub fn kind_of(name: &str, has_device: bool, is_bridge: bool) -> &'static str {
    if has_device {
        "physical"
    } else if is_bridge || name.starts_with("docker") || name.starts_with("br-") {
        "bridge"
    } else {
        "virtual"
    }
}

/// `docker inspect --format '{{.Name}}|{{.State.Pid}}|{{.HostConfig.NetworkMode}}'` lines.
pub fn parse_inspect(text: &str) -> Vec<(String, u32, String)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.trim().split('|');
            let name = f.next()?.trim_start_matches('/').to_owned();
            let pid: u32 = f.next()?.parse().ok()?;
            let network = f.next()?.to_owned();
            (pid > 0 && !name.is_empty()).then_some((name, pid, network))
        })
        .collect()
}

/// What `docker inspect` says about a container beyond the first three fields:
/// `image|started|net=ip,net=ip,|port->host,port->host,|project`.
pub fn parse_details(line: &str) -> (String, String, Vec<(String, String)>, String, String) {
    let f: Vec<&str> = line.trim().split('|').collect();
    let at = |i: usize| f.get(i).map(|x| x.trim().to_owned()).unwrap_or_default();
    let networks = at(5)
        .split(',')
        .filter_map(|x| x.split_once('='))
        .map(|(n, ip)| (n.to_owned(), ip.to_owned()))
        .collect();
    let ports = at(6)
        .split(',')
        .filter(|p| p.contains("->"))
        .collect::<Vec<_>>()
        .join(", ");
    (at(3), at(4), networks, ports, at(7))
}

fn read_links() -> Vec<Link> {
    let mut out = Vec::new();
    let dev = fs::read_to_string("/proc/net/dev").unwrap_or_default();
    for (name, rx, tx) in parse_net_all(&dev) {
        // Containers are drawn as themselves, not by their cable.
        if name == "lo" || name.starts_with("veth") {
            continue;
        }
        let sys = format!("/sys/class/net/{name}");
        let up = fs::read_to_string(format!("{sys}/operstate"))
            .is_ok_and(|s| matches!(s.trim(), "up" | "unknown"));
        out.push(Link {
            kind: kind_of(
                &name,
                std::path::Path::new(&format!("{sys}/device")).exists(),
                std::path::Path::new(&format!("{sys}/bridge")).exists(),
            )
            .into(),
            name,
            up,
            rx,
            tx,
            network: String::new(),
            ..Link::default()
        });
    }
    if std::path::Path::new("/var/run/docker.sock").exists() {
        let ids = Command::new("docker")
            .args(["ps", "-q"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let ids: Vec<&str> = ids.split_whitespace().collect();
        if !ids.is_empty() {
            let mut args = vec![
                "inspect",
                "--format",
                "{{.Name}}|{{.State.Pid}}|{{.HostConfig.NetworkMode}}|{{.Config.Image}}|{{.State.StartedAt}}|{{range $k,$v := .NetworkSettings.Networks}}{{$k}}={{$v.IPAddress}},{{end}}|{{range $p,$b := .NetworkSettings.Ports}}{{$p}}{{range $b}}->{{.HostPort}}{{end}},{{end}}|{{index .Config.Labels \"com.docker.compose.project\"}}",
            ];
            args.extend(ids);
            let inspected = Command::new("docker")
                .args(args)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let details: std::collections::HashMap<String, _> = inspected
                .lines()
                .filter_map(|l| {
                    let name = l.split('|').next()?.trim_start_matches('/').to_owned();
                    Some((name, parse_details(l)))
                })
                .collect();
            for (name, pid, network) in parse_inspect(&inspected) {
                let (image, started, networks, ports, project) =
                    details.get(&name).cloned().unwrap_or_default();
                // A container on the host network has the host's own counters.
                let (rx, tx) = if network == "host" {
                    (0, 0)
                } else {
                    parse_net_all(
                        &fs::read_to_string(format!("/proc/{pid}/net/dev")).unwrap_or_default(),
                    )
                    .into_iter()
                    .filter(|(n, _, _)| n != "lo")
                    .fold((0, 0), |a, (_, r, t)| (a.0 + r, a.1 + t))
                };
                out.push(Link {
                    name,
                    kind: "container".into(),
                    up: true,
                    rx,
                    tx,
                    network,
                    image,
                    started,
                    networks,
                    ports,
                    project,
                });
            }
        }
    }
    out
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
        links: read_links(),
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
    fn every_interface_and_container_is_read() {
        let text = "h1\nh2\n    lo: 9 1 0 0 0 0 0 0 9 1 0 0 0 0 0 0\n  eth0: 1000 5 0 0 0 0 0 0 400 3 0 0 0 0 0 0\nveth1: 7 1 0 0 0 0 0 0 8 1 0 0 0 0 0 0\n";
        let all = parse_net_all(text);
        assert_eq!(all.len(), 3);
        assert_eq!(all[1], ("eth0".to_owned(), 1000, 400));
        assert_eq!(kind_of("eth0", true, false), "physical");
        assert_eq!(kind_of("docker0", false, true), "bridge");
        assert_eq!(kind_of("wg0", false, false), "virtual");
        let c = parse_inspect("/web|1234|bridge\n/old|0|bridge\n/db|99|appnet\nnonsense\n");
        assert_eq!(
            c,
            [
                ("web".to_owned(), 1234, "bridge".to_owned()),
                ("db".to_owned(), 99, "appnet".to_owned())
            ]
        );
    }

    #[test]
    fn details_of_a_container_are_read_from_the_same_line() {
        let (image, started, nets, ports, project) = parse_details(
            "/web|1|appnet|nginx:1|2026-12-01T10:00:00Z|appnet=172.18.0.2,bridge=172.17.0.3,|80/tcp->8080,443/tcp,|shop",
        );
        assert_eq!(image, "nginx:1");
        assert!(started.starts_with("2026-12-01"));
        assert_eq!(nets[0], ("appnet".to_owned(), "172.18.0.2".to_owned()));
        assert_eq!(nets.len(), 2);
        assert_eq!(ports, "80/tcp->8080");
        assert_eq!(project, "shop");
        // An old line with three fields gives empty details, not a failure.
        assert_eq!(parse_details("/web|1|bridge").0, "");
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
