//! Read-only latency analysis: CPU isolation, interrupts, C-states, memory, network card settings and time.
//!
//! Nothing here changes the system. Boot parameters are only printed for the administrator, who must
//! apply them by hand and needs console access to recover from a bad choice.
use std::{
    fs,
    path::{Path, PathBuf},
};

pub type Runner<'a> = &'a dyn Fn(&str, &[&str]) -> Option<String>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NumaNode {
    pub id: usize,
    pub cpus: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Irq {
    pub number: u32,
    pub name: String,
    pub affinity: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Nic {
    pub name: String,
    pub driver: Option<String>,
    pub numa_node: Option<i64>,
    pub irqs: Vec<Irq>,
    /// Offload features: name -> on/off (fixed features are skipped).
    pub features: Vec<(String, bool)>,
    pub adaptive_rx: Option<bool>,
    pub rx_usecs: Option<u32>,
    pub ring_rx: Option<(u32, u32)>,
    pub channels: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Default)]
pub struct Latency {
    pub virtualized: bool,
    pub cpu_count: usize,
    pub numa: Vec<NumaNode>,
    pub siblings: Vec<(usize, Vec<usize>)>,
    pub cmdline: String,
    pub cpuidle_driver: Option<String>,
    /// (state name, exit latency in microseconds, disabled)
    pub cstates: Vec<(String, u32, bool)>,
    pub pstate_status: Option<String>,
    pub turbo_disabled: Option<bool>,
    pub thp: Option<String>,
    pub hugepages_total: Option<u64>,
    pub hugepage_kib: Option<u64>,
    pub ksm_running: Option<bool>,
    pub numa_balancing: Option<bool>,
    pub nmi_watchdog: Option<bool>,
    pub clocksource: Option<String>,
    pub clocksources: Vec<String>,
    pub ptp_devices: Vec<String>,
    pub time_services: Vec<String>,
    pub chrony: Option<String>,
    pub irqbalance_active: bool,
    /// Soft limit of open files for this process, as a default hint for services.
    pub nofile_soft: Option<u64>,
    /// Real file systems mounted without `noatime`/`relatime` (strict access times).
    pub strict_atime_mounts: Vec<String>,
    pub tcp_congestion: Option<String>,
    pub nics: Vec<Nic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Info,
    Candidate,
    Warn,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub area: &'static str,
    pub level: Level,
    pub text: String,
    /// What the administrator can do by hand; empty when there is nothing to do.
    pub how: String,
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

pub fn parse_cpulist(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in text.trim().split(',').filter(|p| !p.is_empty()) {
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>())
                && a <= b
                && b - a < 4096
            {
                out.extend(a..=b);
            }
        } else if let Ok(n) = part.trim().parse() {
            out.push(n);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

pub fn format_cpulist(cpus: &[usize]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < cpus.len() {
        let mut j = i;
        while j + 1 < cpus.len() && cpus[j + 1] == cpus[j] + 1 {
            j += 1;
        }
        parts.push(if i == j {
            cpus[i].to_string()
        } else {
            format!("{}-{}", cpus[i], cpus[j])
        });
        i = j + 1;
    }
    parts.join(",")
}

fn selected_word(text: &str) -> Option<String> {
    text.split_whitespace()
        .find_map(|w| w.strip_prefix('[').and_then(|w| w.strip_suffix(']')))
        .map(str::to_owned)
}

pub fn gather(root: &Path, virtualized: bool, run: Runner) -> Latency {
    let sys = root.join("sys");
    let proc_ = root.join("proc");
    let mut l = Latency {
        virtualized,
        cmdline: read(proc_.join("cmdline")).unwrap_or_default(),
        ..Default::default()
    };
    // CPUs, siblings, NUMA.
    let cpu_dir = sys.join("devices/system/cpu");
    let mut ids: Vec<usize> = fs::read_dir(&cpu_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_prefix("cpu")?
                .parse::<usize>()
                .ok()
        })
        .collect();
    ids.sort_unstable();
    l.cpu_count = ids.len();
    for id in &ids {
        if let Some(s) = read(cpu_dir.join(format!("cpu{id}/topology/thread_siblings_list"))) {
            l.siblings.push((*id, parse_cpulist(&s)));
        }
    }
    let node_dir = sys.join("devices/system/node");
    let mut nodes: Vec<NumaNode> = fs::read_dir(&node_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e
                .file_name()
                .to_str()?
                .strip_prefix("node")?
                .parse::<usize>()
                .ok()?;
            let cpus = parse_cpulist(&read(e.path().join("cpulist"))?);
            Some(NumaNode { id, cpus })
        })
        .collect();
    nodes.sort_by_key(|n| n.id);
    l.numa = nodes;
    // Idle states, frequency.
    l.cpuidle_driver = read(cpu_dir.join("cpuidle/current_driver"));
    for n in 0..16 {
        let dir = cpu_dir.join(format!("cpu0/cpuidle/state{n}"));
        let Some(name) = read(dir.join("name")) else {
            break;
        };
        let latency = read(dir.join("latency"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let disabled = read(dir.join("disable")).is_some_and(|v| v == "1");
        l.cstates.push((name, latency, disabled));
    }
    l.pstate_status = read(cpu_dir.join("intel_pstate/status"));
    l.turbo_disabled = read(cpu_dir.join("intel_pstate/no_turbo"))
        .map(|v| v == "1")
        .or_else(|| read(cpu_dir.join("cpufreq/boost")).map(|v| v == "0"));
    // Memory.
    l.thp =
        read(sys.join("kernel/mm/transparent_hugepage/enabled")).and_then(|t| selected_word(&t));
    l.ksm_running = read(sys.join("kernel/mm/ksm/run")).map(|v| v == "1");
    l.numa_balancing = read(proc_.join("sys/kernel/numa_balancing")).map(|v| v == "1");
    l.nmi_watchdog = read(proc_.join("sys/kernel/nmi_watchdog")).map(|v| v == "1");
    if let Some(meminfo) = read(proc_.join("meminfo")) {
        for line in meminfo.lines() {
            let mut it = line.split_whitespace();
            match it.next() {
                Some("HugePages_Total:") => {
                    l.hugepages_total = it.next().and_then(|v| v.parse().ok())
                }
                Some("Hugepagesize:") => l.hugepage_kib = it.next().and_then(|v| v.parse().ok()),
                _ => {}
            }
        }
    }
    // Time.
    let cs = sys.join("devices/system/clocksource/clocksource0");
    l.clocksource = read(cs.join("current_clocksource"));
    l.clocksources = read(cs.join("available_clocksource"))
        .map(|t| t.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_default();
    l.ptp_devices = fs::read_dir(root.join("dev"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| n.starts_with("ptp") && n[3..].bytes().all(|b| b.is_ascii_digit()))
        .collect();
    l.ptp_devices.sort();
    for service in [
        "chrony",
        "chronyd",
        "systemd-timesyncd",
        "ntpd",
        "ntpsec",
        "ptp4l",
        "phc2sys",
    ] {
        if run("/usr/bin/systemctl", &["is-active", service]).is_some_and(|s| s == "active")
            && !(service == "chronyd" && l.time_services.iter().any(|s| s == "chrony"))
        {
            l.time_services.push(service.to_owned());
        }
    }
    if l.time_services.iter().any(|s| s.starts_with("chrony")) {
        l.chrony = run("/usr/bin/chronyc", &["tracking"]);
    }
    l.irqbalance_active =
        run("/usr/bin/systemctl", &["is-active", "irqbalance"]).is_some_and(|s| s == "active");
    l.nofile_soft = read(proc_.join("self/limits")).and_then(|t| {
        t.lines()
            .find(|l| l.starts_with("Max open files"))
            .and_then(|l| l.split_whitespace().nth(3).and_then(|v| v.parse().ok()))
    });
    for line in read(proc_.join("mounts")).unwrap_or_default().lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 4
            && matches!(f[2], "ext4" | "xfs" | "btrfs" | "f2fs")
            && !f[3].split(',').any(|o| o == "noatime" || o == "relatime")
        {
            l.strict_atime_mounts.push(f[1].to_owned());
        }
    }
    l.tcp_congestion = read(proc_.join("sys/net/ipv4/tcp_congestion_control"));
    // Network cards and their interrupts.
    let names = interrupt_names(&proc_);
    let mut ifs: Vec<String> = fs::read_dir(sys.join("class/net"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    ifs.sort();
    for name in ifs {
        let dev = sys.join("class/net").join(&name).join("device");
        if !dev.exists() {
            continue; // lo, bridges, veth, tun: no hardware behind them
        }
        let mut nic = Nic {
            name: name.clone(),
            driver: fs::read_link(dev.join("driver"))
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            numa_node: read(dev.join("numa_node")).and_then(|v| v.parse().ok()),
            ..Default::default()
        };
        let mut irqs: Vec<u32> = fs::read_dir(dev.join("msi_irqs"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect();
        irqs.sort_unstable();
        for n in irqs {
            nic.irqs.push(Irq {
                number: n,
                name: names.get(&n).cloned().unwrap_or_default(),
                affinity: read(proc_.join(format!("irq/{n}/smp_affinity_list")))
                    .map(|s| parse_cpulist(&s))
                    .unwrap_or_default(),
            });
        }
        if let Some(t) = run("/usr/sbin/ethtool", &["-k", &name]) {
            nic.features = parse_features(&t);
        }
        if let Some(t) = run("/usr/sbin/ethtool", &["-c", &name]) {
            (nic.adaptive_rx, nic.rx_usecs) = parse_coalesce(&t);
        }
        if let Some(t) = run("/usr/sbin/ethtool", &["-g", &name]) {
            nic.ring_rx = parse_pair(&t, "RX:");
        }
        if let Some(t) = run("/usr/sbin/ethtool", &["-l", &name]) {
            nic.channels = parse_pair(&t, "Combined:");
        }
        l.nics.push(nic);
    }
    l
}

fn interrupt_names(proc_: &Path) -> std::collections::BTreeMap<u32, String> {
    let mut map = std::collections::BTreeMap::new();
    for line in read(proc_.join("interrupts")).unwrap_or_default().lines() {
        let line = line.trim_start();
        if let Some((num, rest)) = line.split_once(':')
            && let Ok(n) = num.parse::<u32>()
            && let Some(last) = rest.split_whitespace().last()
        {
            map.insert(n, last.to_owned());
        }
    }
    map
}

pub fn parse_features(text: &str) -> Vec<(String, bool)> {
    text.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            if l.contains("[fixed]") || name.contains(' ') {
                return None;
            }
            match rest.split_whitespace().next()? {
                "on" => Some((name.to_owned(), true)),
                "off" => Some((name.to_owned(), false)),
                _ => None,
            }
        })
        .collect()
}

pub fn parse_coalesce(text: &str) -> (Option<bool>, Option<u32>) {
    let mut adaptive = None;
    let mut usecs = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Adaptive RX:") {
            adaptive = rest.split_whitespace().next().map(|v| v == "on");
        } else if let Some(rest) = line.strip_prefix("rx-usecs:") {
            usecs = rest.trim().parse().ok();
        }
    }
    (adaptive, usecs)
}

/// Returns (current, maximum) for a line label such as `RX:` or `Combined:`.
/// The first block of ethtool output holds the maximums, the second the current values.
pub fn parse_pair(text: &str, label: &str) -> Option<(u32, u32)> {
    let values: Vec<u32> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix(label))
        .filter_map(|r| r.trim().parse().ok())
        .collect();
    match values.as_slice() {
        [max, current, ..] => Some((*current, *max)),
        _ => None,
    }
}

/// CPUs to keep for the system and housekeeping: the first core and its hyper-thread siblings.
pub fn housekeeping(l: &Latency) -> Vec<usize> {
    let mut hk: Vec<usize> = l
        .siblings
        .iter()
        .find(|(id, _)| *id == 0)
        .map(|(_, s)| s.clone())
        .unwrap_or_else(|| vec![0]);
    hk.sort_unstable();
    hk
}

/// Example isolation: every CPU except the housekeeping ones. The administrator must adjust it
/// to the real application; Tunewright does not know how many cores the workload needs.
pub fn example_isolation(l: &Latency) -> Option<(Vec<usize>, Vec<usize>)> {
    if l.cpu_count < 4 {
        return None;
    }
    let hk = housekeeping(l);
    let isolated: Vec<usize> = (0..l.cpu_count).filter(|c| !hk.contains(c)).collect();
    (!isolated.is_empty()).then_some((hk, isolated))
}

pub fn boot_line(hk: &[usize], isolated: &[usize]) -> String {
    let iso = format_cpulist(isolated);
    format!(
        "isolcpus=managed_irq,domain,{iso} nohz_full={iso} rcu_nocbs={iso} irqaffinity={}",
        format_cpulist(hk)
    )
}

fn has_param(cmdline: &str, name: &str) -> bool {
    cmdline
        .split_whitespace()
        .any(|w| w == name || w.starts_with(&format!("{name}=")))
}

/// Checks the list the administrator gave: valid CPUs and at least one left for the system.
pub fn check_isolation(l: &Latency, wanted: &[usize]) -> anyhow::Result<(Vec<usize>, Vec<usize>)> {
    anyhow::ensure!(!wanted.is_empty(), "The isolation list is empty");
    anyhow::ensure!(
        wanted.iter().all(|c| *c < l.cpu_count),
        "The list names a CPU that does not exist (this host has {} CPUs)",
        l.cpu_count
    );
    let hk: Vec<usize> = (0..l.cpu_count).filter(|c| !wanted.contains(c)).collect();
    anyhow::ensure!(
        !hk.is_empty() && hk.len() * 8 >= l.cpu_count.min(8),
        "Leave at least one CPU (preferably a whole core) for the system and kernel threads"
    );
    Ok((hk, wanted.to_vec()))
}

pub fn findings(l: &Latency, isolate: Option<&[usize]>) -> Vec<Finding> {
    let mut f = Vec::new();
    let mut add = |area, level, text: String, how: &str| {
        f.push(Finding {
            area,
            level,
            text,
            how: how.to_owned(),
        })
    };
    if l.virtualized {
        add(
            "Host",
            Level::Info,
            "This is a virtual machine. The hypervisor controls CPU frequency, idle states and where interrupts run, so most hardware settings below cannot be judged or changed from here.".into(),
            "",
        );
    }
    // CPU isolation.
    let proposal = match isolate {
        Some(list) => check_isolation(l, list).ok(),
        None => example_isolation(l),
    };
    let isolated_now = has_param(&l.cmdline, "isolcpus") || has_param(&l.cmdline, "nohz_full");
    if isolated_now {
        add(
            "CPU isolation",
            Level::Info,
            "Isolation parameters are already on the kernel command line.".into(),
            "",
        );
    } else if let Some((hk, iso)) = proposal {
        add(
            "CPU isolation",
            if l.virtualized {
                Level::Info
            } else {
                Level::Candidate
            },
            format!(
                "Dedicated cores keep other work, timer ticks and interrupts away from the latency-critical program. Example for this host: keep CPU {} for the system, isolate {}. The right split depends on how many threads your program really needs.",
                format_cpulist(&hk),
                format_cpulist(&iso)
            ),
            &format!(
                "Add to GRUB_CMDLINE_LINUX in /etc/default/grub: {}  — then update-grub and reboot. Keep console access and the old boot entry; Tunewright cannot undo this for you if the machine does not come back.",
                boot_line(&hk, &iso)
            ),
        );
    } else {
        add(
            "CPU isolation",
            Level::Info,
            format!(
                "{} CPUs: too few to dedicate cores; isolation is not suggested.",
                l.cpu_count
            ),
            "",
        );
    }
    if l.numa.len() > 1 {
        for nic in &l.nics {
            if let Some(node) = nic.numa_node.filter(|n| *n >= 0)
                && let Some(n) = l.numa.iter().find(|n| n.id as i64 == node)
            {
                add(
                    "NUMA",
                    Level::Info,
                    format!(
                        "{} sits on NUMA node {} (CPUs {}). Run the program on those CPUs so packets do not cross sockets.",
                        nic.name,
                        node,
                        format_cpulist(&n.cpus)
                    ),
                    "",
                );
            }
        }
    }
    // Interrupts.
    if l.irqbalance_active {
        add(
            "Interrupts",
            Level::Candidate,
            "irqbalance is running. It moves interrupts around and can undo manual pinning.".into(),
            "To pin interrupts yourself: systemctl disable --now irqbalance, then write CPU lists to /proc/irq/N/smp_affinity_list.",
        );
    }
    // Idle states and frequency.
    let deep: Vec<_> = l
        .cstates
        .iter()
        .filter(|(_, lat, dis)| *lat > 10 && !dis)
        .collect();
    if !deep.is_empty() && !l.virtualized {
        add(
            "C-states",
            Level::Candidate,
            format!(
                "Deep idle states are enabled ({}). Waking from them costs microseconds to tens of microseconds. Limiting them lowers latency and raises power use and heat.",
                deep.iter()
                    .map(|(n, lat, _)| format!("{n} {lat}µs"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "Test with processor.max_cstate=1 (intel_idle.max_cstate=1) on the command line, or write 1 to the state's `disable` file at runtime. Measure with `tw bench` before keeping it.",
        );
    }
    if let Some(true) = l.turbo_disabled {
        add(
            "Turbo",
            Level::Info,
            "Turbo boost is off: peak speed is lower but frequency is steadier.".into(),
            "",
        );
    } else if l.turbo_disabled == Some(false) && !l.virtualized {
        add(
            "Turbo",
            Level::Info,
            "Turbo boost is on: higher peak speed, but frequency can vary with temperature and load. Some low-latency setups prefer a fixed frequency.".into(),
            "Decide by measurement. Intel: echo 1 > /sys/devices/system/cpu/intel_pstate/no_turbo",
        );
    }
    // Memory.
    if matches!(l.thp.as_deref(), Some("always")) {
        add(
            "Memory",
            Level::Candidate,
            "Transparent Huge Pages are set to always. Background compaction can cause latency spikes.".into(),
            "Use `madvise` or `never`: echo madvise > /sys/kernel/mm/transparent_hugepage/enabled (or transparent_hugepage=never on the command line).",
        );
    }
    if l.numa_balancing == Some(true) && l.numa.len() > 1 {
        add(
            "Memory",
            Level::Candidate,
            "Automatic NUMA balancing is on. It moves pages and threads between sockets, which adds jitter for a program that you place by hand.".into(),
            "sysctl kernel.numa_balancing=0 (only if you pin the program and its memory yourself).",
        );
    }
    if l.ksm_running == Some(true) {
        add(
            "Memory",
            Level::Candidate,
            "Kernel same-page merging (KSM) is running. Its scanner uses CPU and can stall memory access.".into(),
            "echo 0 > /sys/kernel/mm/ksm/run",
        );
    }
    if l.hugepages_total == Some(0) {
        add(
            "Memory",
            Level::Info,
            "No huge pages are reserved. Programs that use them (databases, DPDK, some trading engines) need a size taken from the program's own documentation or measured use; Tunewright does not guess it.".into(),
            "",
        );
    }
    if l.nmi_watchdog == Some(true) && !l.virtualized {
        add(
            "Kernel",
            Level::Info,
            "The NMI watchdog is on; it interrupts every CPU periodically. Some setups turn it off, at the cost of losing hard-lockup detection.".into(),
            "nmi_watchdog=0 on the command line, if you accept that.",
        );
    }
    // Limits, mounts, TCP.
    if let Some(n) = l.nofile_soft.filter(|n| *n < 65536) {
        add(
            "Limits",
            Level::Info,
            format!(
                "The open-file limit of this shell is {n}. A busy server (many connections, a node's database) can hit it; the limit that matters is the one of the service itself."
            ),
            "Set LimitNOFILE= in the service's systemd unit (systemctl edit NAME), then restart that service yourself. Tunewright does not restart services.",
        );
    }
    if !l.strict_atime_mounts.is_empty() {
        add(
            "Disk",
            Level::Info,
            format!(
                "Access times are written on every read on: {}. noatime avoids those writes.",
                l.strict_atime_mounts.join(", ")
            ),
            "Add noatime to the mount options in /etc/fstab and remount; check that no program needs access times first (a few mail and backup tools do).",
        );
    }
    if let Some(cc) = &l.tcp_congestion
        && cc != "bbr"
        && cc != "cubic"
    {
        add(
            "Network",
            Level::Info,
            format!("TCP congestion control is {cc}, which is not the usual default (cubic)."),
            "",
        );
    }
    // Time.
    match l.clocksource.as_deref() {
        Some("tsc") | None => {}
        Some(_) if l.virtualized => {}
        Some(other) => add(
            "Time",
            Level::Warn,
            format!(
                "The clock source is {other}, not tsc. Reading time is slower, which matters when you timestamp every message."
            ),
            "Check dmesg for why tsc was rejected before forcing it; tsc=reliable is only right on hardware you know has a stable TSC.",
        ),
    }
    if l.time_services.is_empty() {
        add(
            "Time",
            Level::Warn,
            "No time synchronisation service is running (chrony, systemd-timesyncd, ntpd, ptp4l)."
                .into(),
            "Install and start chrony.",
        );
    } else {
        add(
            "Time",
            Level::Info,
            format!("Time service: {}.", l.time_services.join(", ")),
            "",
        );
    }
    if !l.ptp_devices.is_empty() {
        let running = l.time_services.iter().any(|s| s == "ptp4l");
        add(
            "Time",
            Level::Info,
            format!(
                "Hardware clock device(s) {} present{}.",
                l.ptp_devices.join(", "),
                if running {
                    "; ptp4l is running"
                } else {
                    "; no ptp4l service is running"
                }
            ),
            "",
        );
    }
    // Network cards.
    for nic in &l.nics {
        let ctx = nic
            .driver
            .as_deref()
            .map(|d| format!("{} ({d})", nic.name))
            .unwrap_or_else(|| nic.name.clone());
        if nic.adaptive_rx == Some(true) {
            add(
                "Network card",
                Level::Candidate,
                format!(
                    "{ctx}: adaptive interrupt coalescing is on. The card changes its own delay with load, which makes latency vary."
                ),
                &format!(
                    "ethtool -C {} adaptive-rx off rx-usecs <small value>; measure before keeping.",
                    nic.name
                ),
            );
        } else if let Some(us) = nic.rx_usecs.filter(|u| *u > 0) {
            add(
                "Network card",
                Level::Info,
                format!(
                    "{ctx}: receive interrupts are delayed by {us} µs to save CPU. Lower values cut latency and raise CPU load."
                ),
                &format!("ethtool -C {} rx-usecs 0 (test first)", nic.name),
            );
        }
        for (name, on) in &nic.features {
            if *on && name == "large-receive-offload" {
                add(
                    "Network card",
                    Level::Candidate,
                    format!(
                        "{ctx}: large-receive-offload is on. It merges packets, which delays them and breaks forwarding."
                    ),
                    &format!("ethtool -K {} lro off", nic.name),
                );
            }
        }
        if let Some((cur, max)) = nic.channels
            && max > 1
            && cur == max
            && l.cpu_count > 0
            && cur as usize > l.cpu_count
        {
            add(
                "Network card",
                Level::Info,
                format!("{ctx}: {cur} queues for {} CPUs.", l.cpu_count),
                "",
            );
        }
        let hit: Vec<_> = if let Some((_, iso)) = isolate.and_then(|i| check_isolation(l, i).ok()) {
            nic.irqs
                .iter()
                .filter(|q| q.affinity.iter().any(|c| iso.contains(c)))
                .map(|q| q.number.to_string())
                .collect()
        } else {
            Vec::new()
        };
        if !hit.is_empty() {
            add(
                "Interrupts",
                Level::Warn,
                format!(
                    "{ctx}: interrupts {} would land on isolated CPUs unless you move them.",
                    hit.join(", ")
                ),
                "Pin them to the housekeeping CPUs or to the cores your program polls from.",
            );
        }
    }
    f
}

pub fn render(l: &Latency, items: &[Finding]) -> String {
    let mut out = String::from("Latency review (read-only; nothing was changed)\n\n");
    out.push_str(&format!(
        "CPUs: {}   NUMA nodes: {}   Type: {}\n",
        l.cpu_count,
        l.numa.len().max(1),
        if l.virtualized {
            "virtual machine"
        } else {
            "bare metal"
        }
    ));
    if let Some(c) = &l.clocksource {
        out.push_str(&format!("Clock source: {c}\n"));
    }
    out.push_str(&format!(
        "Kernel command line: {}\n",
        if l.cmdline.is_empty() {
            "unknown"
        } else {
            &l.cmdline
        }
    ));
    if !l.nics.is_empty() {
        out.push_str("\nNetwork cards:\n");
        for n in &l.nics {
            out.push_str(&format!(
                "  {}  driver={}  numa={}  interrupts={}  queues={}\n",
                n.name,
                n.driver.as_deref().unwrap_or("?"),
                n.numa_node
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "?".into()),
                n.irqs.len(),
                n.channels
                    .map(|(c, m)| format!("{c}/{m}"))
                    .unwrap_or_else(|| "?".into()),
            ));
        }
    }
    out.push('\n');
    for level in [Level::Warn, Level::Candidate, Level::Info] {
        for item in items.iter().filter(|i| i.level == level) {
            let tag = match level {
                Level::Warn => "WARNING  ",
                Level::Candidate => "CANDIDATE",
                Level::Info => "INFO     ",
            };
            out.push_str(&format!("{tag} {}: {}\n", item.area, item.text));
            if !item.how.is_empty() {
                out.push_str(&format!("           By hand: {}\n", item.how));
            }
        }
    }
    out.push_str("\nA candidate is something worth testing, not a promise. Measure with `tw bench` before and after, on the real hardware.\nBoot parameters are never written by Tunewright; a wrong choice can stop the machine from booting.\n");
    out
}

/// Runs a fixed program with fixed arguments; used by the CLI.
pub fn system_runner(program: &str, args: &[&str]) -> Option<String> {
    if !Path::new(program).exists() {
        return None;
    }
    crate::scan::fixed_command(program, args)
}

pub fn root_path() -> PathBuf {
    PathBuf::from("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn host() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        put(
            r,
            "proc/self/limits",
            "Max open files            1024                 524288               files     \n",
        );
        put(
            r,
            "proc/mounts",
            "/dev/sda1 / ext4 rw 0 0\n/dev/sdb1 /data xfs rw,relatime 0 0\ntmpfs /run tmpfs rw 0 0\n",
        );
        for c in 0..8 {
            let sib = format!("{},{}", c % 4, c % 4 + 4);
            put(
                r,
                &format!("sys/devices/system/cpu/cpu{c}/topology/thread_siblings_list"),
                &sib,
            );
        }
        put(r, "sys/devices/system/node/node0/cpulist", "0-7");
        put(
            r,
            "proc/cmdline",
            "BOOT_IMAGE=/vmlinuz root=/dev/sda1 ro quiet",
        );
        put(r, "sys/devices/system/cpu/cpu0/cpuidle/state0/name", "POLL");
        put(r, "sys/devices/system/cpu/cpu0/cpuidle/state0/latency", "0");
        put(r, "sys/devices/system/cpu/cpu0/cpuidle/state1/name", "C6");
        put(
            r,
            "sys/devices/system/cpu/cpu0/cpuidle/state1/latency",
            "133",
        );
        put(
            r,
            "sys/kernel/mm/transparent_hugepage/enabled",
            "[always] madvise never",
        );
        put(r, "sys/kernel/mm/ksm/run", "1");
        put(
            r,
            "sys/devices/system/clocksource/clocksource0/current_clocksource",
            "hpet",
        );
        put(r, "sys/class/net/eth0/device/numa_node", "0");
        put(r, "sys/class/net/eth0/device/msi_irqs/40", "");
        put(r, "proc/irq/40/smp_affinity_list", "2-3");
        put(
            r,
            "proc/interrupts",
            "  40:  1 2 PCI-MSI 1-edge eth0-rx-0\n",
        );
        d
    }

    #[test]
    fn cpu_lists_round_trip() {
        assert_eq!(parse_cpulist("0-2,5,7-8"), vec![0, 1, 2, 5, 7, 8]);
        assert_eq!(format_cpulist(&[0, 1, 2, 5, 7, 8]), "0-2,5,7-8");
        assert!(parse_cpulist("9-1,x").is_empty());
    }

    #[test]
    fn ethtool_output_is_parsed() {
        let f = parse_features(
            "Features for eth0:\nlarge-receive-offload: on\ngeneric-receive-offload: off\ntx-vlan-offload: on [fixed]\n",
        );
        assert_eq!(
            f,
            vec![
                ("large-receive-offload".to_owned(), true),
                ("generic-receive-offload".to_owned(), false)
            ]
        );
        assert_eq!(
            parse_coalesce("Adaptive RX: on  TX: off\nrx-usecs: 50\n"),
            (Some(true), Some(50))
        );
        let ring = "Pre-set maximums:\nRX:\t\t4096\nCurrent hardware settings:\nRX:\t\t256\n";
        assert_eq!(parse_pair(ring, "RX:"), Some((256, 4096)));
    }

    #[test]
    fn bare_metal_gets_candidates_and_a_boot_line() {
        let d = host();
        let run = |p: &str, a: &[&str]| match (p, a.first().copied()) {
            ("/usr/sbin/ethtool", Some("-c")) => {
                Some("Adaptive RX: on  TX: off\nrx-usecs: 50\n".to_owned())
            }
            ("/usr/bin/systemctl", _) if a.get(1) == Some(&"irqbalance") => Some("active".into()),
            _ => None,
        };
        let l = gather(d.path(), false, &run);
        assert_eq!(l.cpu_count, 8);
        let items = findings(&l, None);
        let text: String = items
            .iter()
            .map(|i| format!("{} {} {}\n", i.area, i.text, i.how))
            .collect();
        assert!(text.contains("isolcpus=managed_irq,domain,1-3,5-7 nohz_full=1-3,5-7 rcu_nocbs=1-3,5-7 irqaffinity=0,4"), "{text}");
        assert!(text.contains("C-states") && text.contains("C6 133µs"));
        assert!(text.contains("Transparent Huge Pages") && text.contains("KSM"));
        assert!(text.contains("irqbalance") && text.contains("adaptive interrupt coalescing"));
        assert!(text.contains("clock source is hpet"));
        assert!(
            text.contains("open-file limit of this shell is 1024"),
            "{text}"
        );
        assert!(text.contains("on: /.") && !text.contains("/data"), "{text}");
    }

    #[test]
    fn a_virtual_machine_gets_no_hardware_advice() {
        let d = host();
        let l = gather(d.path(), true, &|_, _| None);
        let items = findings(&l, None);
        assert!(items.iter().any(|i| i.text.contains("virtual machine")));
        assert!(!items.iter().any(|i| i.area == "C-states"));
    }

    #[test]
    fn administrator_list_is_checked_and_warns_about_interrupts() {
        let d = host();
        let l = gather(d.path(), false, &|_, _| None);
        assert!(check_isolation(&l, &[]).is_err());
        assert!(check_isolation(&l, &[9]).is_err());
        assert!(
            check_isolation(&l, &(0..8).collect::<Vec<_>>()).is_err(),
            "nothing left for the system"
        );
        let items = findings(&l, Some(&[2, 3]));
        assert!(
            items
                .iter()
                .any(|i| i.level == Level::Warn && i.text.contains("interrupts 40"))
        );
    }

    #[test]
    fn already_isolated_hosts_are_not_told_again() {
        let d = host();
        put(d.path(), "proc/cmdline", "ro isolcpus=2-7 nohz_full=2-7");
        let l = gather(d.path(), false, &|_, _| None);
        let text: String = findings(&l, None).iter().map(|i| i.text.clone()).collect();
        assert!(text.contains("already on the kernel command line"));
    }
}
