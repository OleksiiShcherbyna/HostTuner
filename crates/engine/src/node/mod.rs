//! Read-only view of an Ethereum node host: clients, data disk, time sync, limits, THP, buffers.
//! Nothing here starts, stops or restarts a service, and nothing reads key material.
pub mod detect;
pub mod rpc;
pub mod secrets;

use detect::{Layer, NetworkClass, NodeClient};
use secrets::read_text;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskKind {
    Nvme,
    Ssd,
    Rotational,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDisk {
    pub path: PathBuf,
    pub mount_point: String,
    pub device: String,
    pub fs_type: String,
    pub options: Vec<String>,
    pub block: Option<String>,
    pub kind: DiskKind,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimeSync {
    pub service: &'static str,
    pub synchronized: Option<bool>,
    pub offset_seconds: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FdLimits {
    pub pid: u32,
    pub soft: Option<u64>,
    pub hard: Option<u64>,
    pub open: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct NodeScan {
    pub clients: Vec<NodeClient>,
    /// (pid, local API port) for clients whose API answered a listening-port check.
    pub api_ports: Vec<(u32, u16)>,
    pub disks: Vec<DataDisk>,
    pub time_sync: Option<TimeSync>,
    pub limits: Vec<FdLimits>,
    pub thp: Option<String>,
    pub udp_rcvbuf_errors_delta: Option<u64>,
    pub bare_metal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub area: &'static str,
    pub text: String,
    /// Advice only. Tunewright never applies these automatically.
    pub advice: Option<String>,
}

pub fn parse_mounts(text: &str) -> Vec<(String, String, String, Vec<String>)> {
    text.lines()
        .filter_map(|line| {
            let c: Vec<&str> = line.split_whitespace().collect();
            (c.len() >= 4).then(|| {
                (
                    c[0].to_owned(),
                    c[1].replace("\\040", " "),
                    c[2].to_owned(),
                    c[3].split(',').map(str::to_owned).collect(),
                )
            })
        })
        .collect()
}

/// `/dev/nvme0n1p2` -> `nvme0n1`, `/dev/sda3` -> `sda`. LVM, RAID and other virtual devices -> None.
pub fn block_name(device: &str) -> Option<String> {
    let name = device.strip_prefix("/dev/")?;
    if name.starts_with("nvme") || name.starts_with("mmcblk") {
        let base = match name.rfind('p') {
            Some(i) if name[i + 1..].chars().all(|c| c.is_ascii_digit()) && i + 1 < name.len() => {
                &name[..i]
            }
            _ => name,
        };
        return Some(base.to_owned());
    }
    if ["sd", "vd", "xvd", "hd"]
        .iter()
        .any(|p| name.starts_with(p))
    {
        return Some(
            name.trim_end_matches(|c: char| c.is_ascii_digit())
                .to_owned(),
        );
    }
    None
}

fn disk_kind(block: Option<&str>, sys_root: &Path) -> DiskKind {
    let Some(block) = block else {
        return DiskKind::Unknown;
    };
    if block.starts_with("nvme") {
        return DiskKind::Nvme;
    }
    match read_text(&sys_root.join("block").join(block).join("queue/rotational"))
        .ok()
        .as_deref()
        .map(str::trim)
    {
        Some("1") => DiskKind::Rotational,
        Some("0") => DiskKind::Ssd,
        _ => DiskKind::Unknown,
    }
}

#[cfg(unix)]
fn space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let unit = st.f_frsize as u64;
    Some((st.f_blocks as u64 * unit, st.f_bavail as u64 * unit))
}
#[cfg(not(unix))]
fn space(_: &Path) -> Option<(u64, u64)> {
    None
}

/// (total, available) bytes of the file system holding `path`.
pub fn free_space(path: &Path) -> Option<(u64, u64)> {
    space(&nearest_existing(path))
}

fn nearest_existing(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    while !p.exists() && p.pop() {}
    p
}

/// Only metadata is read: the mount table, block-device flags and file-system totals.
pub fn data_disk(path: &Path, mounts: &str, sys_root: &Path) -> Option<DataDisk> {
    let existing = nearest_existing(path);
    let best = parse_mounts(mounts)
        .into_iter()
        .filter(|(_, mp, _, _)| path.starts_with(mp))
        .max_by_key(|(_, mp, _, _)| mp.len())?;
    let block = block_name(&best.0);
    let (total, free) = space(&existing).unwrap_or((0, 0));
    Some(DataDisk {
        path: path.to_path_buf(),
        mount_point: best.1,
        device: best.0,
        fs_type: best.2,
        options: best.3,
        kind: disk_kind(block.as_deref(), sys_root),
        block,
        total_bytes: total,
        free_bytes: free,
    })
}

pub fn parse_limits(text: &str) -> (Option<u64>, Option<u64>) {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Max open files") {
            let mut it = rest.split_whitespace();
            let parse = |s: Option<&str>| {
                s.and_then(|v| {
                    if v == "unlimited" {
                        Some(u64::MAX)
                    } else {
                        v.parse().ok()
                    }
                })
            };
            return (parse(it.next()), parse(it.next()));
        }
    }
    (None, None)
}

pub fn parse_thp(text: &str) -> Option<String> {
    let start = text.find('[')?;
    let end = text[start..].find(']')? + start;
    Some(text[start + 1..end].to_owned())
}

/// `chronyc tracking` output.
pub fn parse_chrony(text: &str) -> TimeSync {
    let mut synchronized = None;
    let mut offset = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "Leap status" => {
                synchronized = Some(!value.to_lowercase().contains("not synchronised"))
            }
            "System time" => {
                let mut parts = value.split_whitespace();
                let magnitude: Option<f64> = parts.next().and_then(|v| v.parse().ok());
                offset = magnitude;
            }
            _ => {}
        }
    }
    TimeSync {
        service: "chrony",
        synchronized,
        offset_seconds: offset,
    }
}

fn fd_limits(pid: u32, proc_root: &Path) -> FdLimits {
    let base = proc_root.join(pid.to_string());
    let (soft, hard) = read_text(&base.join("limits"))
        .map(|t| parse_limits(&t))
        .unwrap_or((None, None));
    // Only the number of entries is counted. Link targets are never read.
    let open = std::fs::read_dir(base.join("fd"))
        .ok()
        .map(|d| d.count() as u64);
    FdLimits {
        pid,
        soft,
        hard,
        open,
    }
}

/// Builds the scan from already collected text, so tests can use fixtures.
pub fn scan_from(
    ps_text: &str,
    ss_text: &str,
    mounts: &str,
    proc_root: &Path,
    sys_root: &Path,
    bare_metal: bool,
) -> NodeScan {
    let clients = detect::parse_ps(ps_text);
    let listeners = crate::scan::parse_ss_listeners(ss_text);
    let mut api_ports = Vec::new();
    for client in &clients {
        let listening: Vec<u16> = listeners
            .iter()
            .filter(|l| {
                l.pid == Some(client.pid) && (l.address == "127.0.0.1" || l.address == "::1")
            })
            .map(|l| l.port)
            .collect();
        let port = client
            .api_port
            .filter(|p| listening.contains(p))
            .or_else(|| {
                detect::default_api_ports(client)
                    .iter()
                    .copied()
                    .find(|p| listening.contains(p))
            });
        if let Some(port) = port {
            api_ports.push((client.pid, port));
        }
    }
    let mut disks = Vec::new();
    for dir in clients.iter().filter_map(|c| c.data_dir.as_ref()) {
        if !disks.iter().any(|d: &DataDisk| d.path == *dir)
            && let Some(disk) = data_disk(dir, mounts, sys_root)
        {
            disks.push(disk);
        }
    }
    NodeScan {
        limits: clients
            .iter()
            .map(|c| fd_limits(c.pid, proc_root))
            .collect(),
        thp: read_text(&sys_root.join("kernel/mm/transparent_hugepage/enabled"))
            .ok()
            .and_then(|t| parse_thp(&t)),
        clients,
        api_ports,
        disks,
        time_sync: None,
        udp_rcvbuf_errors_delta: None,
        bare_metal,
    }
}

/// Real host scan with the fixed commands that are allowed.
pub fn scan_node() -> NodeScan {
    let ps =
        crate::scan::fixed_command("/usr/bin/ps", &["-eo", "pid=,comm=,args="]).unwrap_or_default();
    let ss = crate::scan::fixed_command("/usr/bin/ss", &["-H", "-lntp"]).unwrap_or_default();
    let mounts = read_text(Path::new("/proc/mounts")).unwrap_or_default();
    let host = crate::scan::scan_host();
    let mut scan = scan_from(
        &ps,
        &ss,
        &mounts,
        Path::new("/proc"),
        Path::new("/sys"),
        host.virtualization.is_none(),
    );
    scan.time_sync = crate::scan::fixed_command("/usr/bin/chronyc", &["tracking"])
        .map(|t| parse_chrony(&t))
        .or_else(|| {
            crate::scan::fixed_command(
                "/usr/bin/timedatectl",
                &["show", "-p", "NTPSynchronized", "--value"],
            )
            .map(|v| TimeSync {
                service: "timedatectl",
                synchronized: Some(v.trim() == "yes"),
                offset_seconds: None,
            })
        });
    let udp = |t: &str| crate::scan::parse_named_counter(t, "Udp:", "RcvbufErrors");
    let first = read_text(Path::new("/proc/net/snmp"))
        .ok()
        .and_then(|t| udp(&t));
    std::thread::sleep(std::time::Duration::from_millis(500));
    let later = read_text(Path::new("/proc/net/snmp"))
        .ok()
        .and_then(|t| udp(&t));
    scan.udp_rcvbuf_errors_delta = first.zip(later).map(|(a, b)| b.saturating_sub(a));
    scan
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64)
}

/// Turns the scan into findings. Every item is information or advice; nothing is applied from here.
pub fn findings(scan: &NodeScan, declared_mainnet: bool) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut add = |level, area, text: String, advice: Option<String>| {
        out.push(Finding {
            level,
            area,
            text,
            advice,
        })
    };
    if scan.clients.is_empty() {
        add(Level::Warn, "clients", "No Ethereum execution, consensus or validator client was detected from the process list.".into(),
            Some("Tell Tunewright which clients you run, or start them and scan again. Tunewright never starts or stops clients.".into()));
    }
    for c in &scan.clients {
        let layer = match c.layer {
            Layer::Execution => "execution",
            Layer::Consensus => "consensus",
            Layer::Validator => "validator",
        };
        add(
            Level::Info,
            "clients",
            format!(
                "{} ({layer}) pid {}, network: {}.",
                c.name,
                c.pid,
                c.network_name
                    .as_deref()
                    .unwrap_or("not stated on the command line")
            ),
            None,
        );
        if c.network != NetworkClass::Testnet && !declared_mainnet {
            add(Level::Problem, "network", format!("{} is not clearly on a testnet, but you did not declare mainnet.", c.name),
                Some("Tunewright treats an unknown network like mainnet. Re-run with --network mainnet and read the strong warning, or fix the client flags.".into()));
        }
    }
    if scan
        .clients
        .iter()
        .filter(|c| c.layer == Layer::Validator)
        .count()
        > 1
    {
        add(Level::Problem, "validator", "More than one validator client process is running on this host.".into(),
            Some("Two validator clients using the same keys can cause slashing. Check this by hand before anything else.".into()));
    }
    for d in &scan.disks {
        let pct = if d.total_bytes > 0 {
            d.free_bytes as f64 * 100.0 / d.total_bytes as f64
        } else {
            0.0
        };
        let level = if pct < 10.0 {
            Level::Problem
        } else if pct < 20.0 {
            Level::Warn
        } else {
            Level::Info
        };
        add(level, "disk", format!("Data directory {} is on {} ({}, {:?}), {} free of {} ({pct:.0}%). No growth history yet.",
            d.path.display(), d.device, d.fs_type, d.kind, gib(d.free_bytes), gib(d.total_bytes)),
            (level != Level::Info).then(|| "Free space is getting low for a growing chain database. Plan more space before the disk fills.".into()));
        if d.kind == DiskKind::Unknown {
            add(
                Level::Info,
                "disk",
                format!(
                    "The type of {} could not be determined (virtual or LVM device).",
                    d.device
                ),
                None,
            );
        }
        let atime = !d.options.iter().any(|o| o == "noatime");
        if atime && matches!(d.kind, DiskKind::Nvme | DiskKind::Ssd) {
            add(
                Level::Info,
                "mount",
                format!("{} is mounted without noatime.", d.mount_point),
                Some(format!(
                    "Optional: add noatime to the options of {} in /etc/fstab and remount. Tunewright never edits /etc/fstab.",
                    d.mount_point
                )),
            );
        }
    }
    match &scan.time_sync {
        None => add(
            Level::Warn,
            "time",
            "No time synchronisation service answered (chronyc or timedatectl).".into(),
            Some("Validators need accurate time. Install and enable chrony.".into()),
        ),
        Some(t) if t.synchronized == Some(false) => add(
            Level::Problem,
            "time",
            format!("{} reports the clock is not synchronised.", t.service),
            Some("Fix time synchronisation before running a validator.".into()),
        ),
        Some(t) => add(
            Level::Info,
            "time",
            format!(
                "{} reports the clock is synchronised{}.",
                t.service,
                t.offset_seconds
                    .map(|o| format!(", offset {o:.6} s"))
                    .unwrap_or_default()
            ),
            None,
        ),
    }
    for l in &scan.limits {
        if let (Some(soft), Some(open)) = (l.soft, l.open)
            && soft != u64::MAX
            && open * 10 >= soft * 8
        {
            let suggest = (soft.max(open) * 2).next_power_of_two();
            add(
                Level::Warn,
                "limits",
                format!(
                    "Process {} uses {open} of {soft} allowed open files.",
                    l.pid
                ),
                Some(format!(
                    "Suggested LimitNOFILE={suggest} in a systemd drop-in for that service, then restart it yourself. Tunewright does not restart services."
                )),
            );
        }
    }
    if scan.thp.as_deref() == Some("always") {
        add(Level::Warn, "thp", "Transparent Huge Pages are set to always.".into(),
            Some("Check your client's documentation. Many recommend madvise or never to avoid latency spikes.".into()));
    }
    if scan.udp_rcvbuf_errors_delta.unwrap_or(0) > 0 {
        add(Level::Warn, "network", "UDP receive-buffer errors grew during the sample.".into(),
            Some("Consider larger net.core.rmem_max after checking available memory. Tunewright does not pick this number for you.".into()));
    }
    if !scan.bare_metal {
        add(Level::Info, "platform", "This host is virtual. CPU governor changes are skipped, and real IRQ and latency behaviour cannot be verified here.".into(), None);
    }
    out
}

/// Read-only calls to the clients' own local APIs. Failures are reported as "unknown", never as success.
pub fn live_report(scan: &NodeScan) -> String {
    let mut text = String::new();
    for (pid, port) in &scan.api_ports {
        let Some(client) = scan.clients.iter().find(|c| c.pid == *pid) else {
            continue;
        };
        match client.layer {
            Layer::Execution => match rpc::execution_state(*port) {
                Ok(s) => text.push_str(&format!(
                    "[live] {} on 127.0.0.1:{port}: {}, block {}, peers {}, lag {}.\n",
                    client.name,
                    if s.syncing { "syncing" } else { "not syncing (caught up)" },
                    s.current_block.map_or("unknown".into(), |b| b.to_string()),
                    s.peers.map_or("unknown".into(), |p| p.to_string()),
                    s.lag_blocks().map_or("none reported".into(), |l| format!("{l} blocks")),
                )),
                Err(e) => text.push_str(&format!("[live] {} on 127.0.0.1:{port}: no answer ({e:#}). Status unknown.\n", client.name)),
            },
            Layer::Consensus => match rpc::consensus_state(*port) {
                Ok(s) => text.push_str(&format!(
                    "[live] {} on 127.0.0.1:{port}: {}, head slot {}, sync distance {}, peers {}.\n",
                    client.name,
                    if s.syncing { "syncing" } else { "synced" },
                    s.head_slot.map_or("unknown".into(), |v| v.to_string()),
                    s.sync_distance.map_or("unknown".into(), |v| v.to_string()),
                    s.peers.map_or("unknown".into(), |p| p.to_string()),
                )),
                Err(e) => text.push_str(&format!("[live] {} on 127.0.0.1:{port}: no answer ({e:#}). Status unknown.\n", client.name)),
            },
            Layer::Validator => {}
        }
    }
    if text.is_empty() {
        text.push_str("[live] No local client API was found listening on 127.0.0.1, so sync state and peers are unknown.\n");
    }
    text
}

pub fn render(scan: &NodeScan, declared_mainnet: bool) -> String {
    let mut text = String::from("ETHEREUM NODE CHECK (read-only)\n");
    for f in findings(scan, declared_mainnet) {
        let tag = match f.level {
            Level::Info => "info   ",
            Level::Warn => "WARNING",
            Level::Problem => "PROBLEM",
        };
        text.push_str(&format!("[{tag}] {}: {}\n", f.area, f.text));
        if let Some(a) = f.advice {
            text.push_str(&format!("          advice: {a}\n"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTS: &str = "/dev/nvme0n1p2 / ext4 rw,relatime 0 0\n/dev/nvme1n1 /data xfs rw,relatime,noquota 0 0\ntmpfs /run tmpfs rw 0 0\n";

    #[test]
    fn block_names_and_kinds() {
        assert_eq!(block_name("/dev/nvme0n1p2").as_deref(), Some("nvme0n1"));
        assert_eq!(block_name("/dev/nvme1n1").as_deref(), Some("nvme1n1"));
        assert_eq!(block_name("/dev/sda3").as_deref(), Some("sda"));
        assert_eq!(block_name("/dev/vdb").as_deref(), Some("vdb"));
        assert_eq!(block_name("/dev/mapper/vg-root"), None);
        assert_eq!(block_name("tmpfs"), None);
    }

    #[test]
    fn longest_mount_wins_for_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let disk = data_disk(Path::new("/data/geth/chaindata"), MOUNTS, dir.path()).unwrap();
        assert_eq!(disk.mount_point, "/data");
        assert_eq!(disk.device, "/dev/nvme1n1");
        assert_eq!(disk.kind, DiskKind::Nvme);
        assert!(disk.options.iter().any(|o| o == "relatime"));
    }

    #[test]
    fn parses_limits_thp_and_chrony() {
        let limits = "Limit Soft Limit Hard Limit Units\nMax open files            1024                 524288               files\n";
        assert_eq!(parse_limits(limits), (Some(1024), Some(524288)));
        assert_eq!(
            parse_thp("always [madvise] never\n").as_deref(),
            Some("madvise")
        );
        let t = parse_chrony(
            "Leap status     : Normal\nSystem time     : 0.000012345 seconds fast of NTP time\n",
        );
        assert_eq!(t.synchronized, Some(true));
        assert!(t.offset_seconds.unwrap() < 0.001);
        assert_eq!(
            parse_chrony("Leap status     : Not synchronised\n").synchronized,
            Some(false)
        );
    }

    fn fixture_scan(ps: &str, ss: &str, dir: &Path) -> NodeScan {
        scan_from(ps, ss, MOUNTS, dir, dir, true)
    }

    #[test]
    fn api_port_must_be_a_loopback_listener_of_that_process() {
        let ps = " 10 geth geth --sepolia --datadir /data/geth --http.port 8546\n";
        let dir = tempfile::tempdir().unwrap();
        let on_lo = "LISTEN 0 4096 127.0.0.1:8546 0.0.0.0:* users:((\"geth\",pid=10,fd=3))\n";
        assert_eq!(
            fixture_scan(ps, on_lo, dir.path()).api_ports,
            vec![(10, 8546)]
        );
        let public = "LISTEN 0 4096 0.0.0.0:8546 0.0.0.0:* users:((\"geth\",pid=10,fd=3))\n";
        assert!(fixture_scan(ps, public, dir.path()).api_ports.is_empty());
        let other = "LISTEN 0 4096 127.0.0.1:8546 0.0.0.0:* users:((\"x\",pid=99,fd=3))\n";
        assert!(fixture_scan(ps, other, dir.path()).api_ports.is_empty());
    }

    #[test]
    fn findings_flag_unknown_network_and_double_validators() {
        let dir = tempfile::tempdir().unwrap();
        let ps = " 1 geth geth --datadir /data/geth\n 2 lighthouse lighthouse vc\n 3 validator validator --sepolia\n";
        let scan = fixture_scan(ps, "", dir.path());
        let f = findings(&scan, false);
        assert!(
            f.iter()
                .any(|x| x.area == "network" && x.level == Level::Problem)
        );
        assert!(
            f.iter()
                .any(|x| x.area == "validator" && x.level == Level::Problem)
        );
        let declared = findings(&scan, true);
        assert!(!declared.iter().any(|x| x.area == "network"));
    }

    #[test]
    fn nofile_advice_is_computed_from_measured_use() {
        let mut scan = NodeScan::default();
        scan.limits.push(FdLimits {
            pid: 5,
            soft: Some(1024),
            hard: Some(4096),
            open: Some(900),
        });
        let f = findings(&scan, true);
        let item = f.iter().find(|x| x.area == "limits").unwrap();
        assert!(item.advice.as_ref().unwrap().contains("LimitNOFILE=2048"));
        assert!(
            item.advice
                .as_ref()
                .unwrap()
                .contains("restart it yourself")
        );
    }

    #[test]
    fn missing_time_sync_and_always_thp_are_reported_as_advice_only() {
        let scan = NodeScan {
            thp: Some("always".into()),
            ..NodeScan::default()
        };
        let f = findings(&scan, true);
        assert!(f.iter().any(|x| x.area == "time" && x.level == Level::Warn));
        assert!(f.iter().any(|x| x.area == "thp" && x.advice.is_some()));
    }

    #[test]
    fn scan_never_attempts_to_read_secret_paths() {
        secrets::ATTEMPTS.with(|a| a.borrow_mut().clear());
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("geth");
        std::fs::create_dir_all(data.join("keystore")).unwrap();
        std::fs::write(data.join("keystore/UTC--canary"), "CANARY-PRIVATE-KEY").unwrap();
        let ps = format!(
            " 10 geth geth --sepolia --datadir {} --password=hunter2\n",
            data.display()
        );
        let scan = scan_from(&ps, "", MOUNTS, dir.path(), dir.path(), true);
        let report = render(&scan, false);
        assert!(
            !report.contains("CANARY")
                && !report.contains("hunter2")
                && !report.contains("keystore")
        );
        let attempts = secrets::ATTEMPTS.with(|a| a.borrow().clone());
        assert!(!attempts.is_empty());
        assert!(
            attempts
                .iter()
                .all(|p| !p.to_lowercase().contains("keystore")),
            "{attempts:?}"
        );
    }

    #[test]
    fn report_has_no_raw_command_lines() {
        let dir = tempfile::tempdir().unwrap();
        let ps =
            " 1 lighthouse lighthouse vc --validators-dir /secret/validators --password=hunter2\n";
        let text = render(&fixture_scan(ps, "", dir.path()), false);
        assert!(!text.contains("hunter2") && !text.contains("/secret"));
    }
}
