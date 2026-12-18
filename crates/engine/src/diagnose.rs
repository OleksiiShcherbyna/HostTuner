//! Read-only bottleneck diagnosis: two samples of `/proc` a few seconds apart.
//!
//! Only process names are read, never command lines, so no secrets end up in the report.
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Default)]
struct Cpu {
    total: u64,
    idle: u64,
    iowait: u64,
    softirq: u64,
    steal: u64,
}

#[derive(Debug, Clone, Default)]
struct Disk {
    ios: u64,
    io_ms_waited: u64,
    busy_ms: u64,
    /// Time requests spent in flight, summed over requests (`aqu-sz` in iostat).
    queue_ms: u64,
}

#[derive(Debug, Clone, Default)]
struct Proc {
    name: String,
    state: char,
    ticks: u64,
    rss_kib: u64,
}

#[derive(Debug, Clone, Default)]
struct Group {
    usage_usec: u64,
    periods: u64,
    throttled: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Sample {
    cpu: Cpu,
    cpus: u64,
    switches: u64,
    /// `avg10` of "some" and "full" per resource; absent on kernels without PSI.
    pressure: HashMap<&'static str, (f64, f64)>,
    mem_total_kib: u64,
    mem_available_kib: u64,
    swap_pages: u64,
    oom_kills: u64,
    tcp_out: u64,
    tcp_retrans: u64,
    softnet_dropped: u64,
    listen_drops: u64,
    /// Tracked connections and the table size; `None` without the conntrack module.
    conntrack: Option<(u64, u64)>,
    /// Container cgroups (cgroup v2), by short ID.
    groups: HashMap<String, Group>,
    disks: HashMap<String, Disk>,
    processes: HashMap<u32, Proc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warn,
    Problem,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Problem => "Problem",
            Level::Warn => "Warning",
            Level::Info => "Info",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub area: &'static str,
    pub level: Level,
    /// What was measured.
    pub text: String,
    /// What to look at next.
    pub next: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskRate {
    pub name: String,
    pub iops: f64,
    pub wait_ms: f64,
    pub busy_percent: f64,
    /// Requests in flight on average.
    pub queue: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopProcess {
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f64,
    pub rss_mib: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopContainer {
    pub id: String,
    pub cpu_percent: f64,
    /// Share of scheduling periods in which the CPU limit stopped the container.
    pub throttled_percent: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Peer {
    pub address: String,
    pub attempts: u32,
    /// TCP connections that failed; this is not the same as packet loss.
    pub failed: u32,
    pub median_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diagnosis {
    pub seconds: f64,
    pub cpus: u64,
    pub cpu_busy_percent: f64,
    pub iowait_percent: f64,
    pub steal_percent: f64,
    pub softirq_percent: f64,
    pub switches_per_second: f64,
    pub memory_available_percent: f64,
    pub swap_pages_per_second: f64,
    pub tcp_retransmit_percent: Option<f64>,
    pub disks: Vec<DiskRate>,
    pub top_cpu: Vec<TopProcess>,
    pub top_memory: Vec<TopProcess>,
    pub top_containers: Vec<TopContainer>,
    pub peer: Option<Peer>,
    /// Worst first. Empty when nothing crossed a threshold in this window.
    pub findings: Vec<Finding>,
}

fn numbers(line: &str) -> Vec<u64> {
    line.split_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect()
}

/// The value of `column` in a `/proc/net/snmp` header and value line pair.
fn snmp(text: &str, protocol: &str, column: &str) -> Option<u64> {
    let mut lines = text.lines().filter(|l| l.starts_with(protocol));
    let header = lines.next()?;
    let values = lines.next()?;
    let at = header.split_whitespace().position(|w| w == column)?;
    values.split_whitespace().nth(at)?.parse().ok()
}

fn pressure(text: &str) -> (f64, f64) {
    let avg10 = |kind: &str| {
        text.lines()
            .find(|l| l.starts_with(kind))
            .and_then(|l| l.split_whitespace().find_map(|w| w.strip_prefix("avg10=")))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    };
    (avg10("some"), avg10("full"))
}

fn processes(proc: &Path, page_kib: u64) -> HashMap<u32, Proc> {
    let Ok(entries) = fs::read_dir(proc) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(e.path().join("stat")).ok()?;
            // The name is in parentheses and may itself contain spaces or parentheses.
            let (head, tail) = stat.rsplit_once(')')?;
            let name = head.split_once('(')?.1;
            let f: Vec<&str> = tail.split_whitespace().collect();
            let at = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok());
            Some((
                pid,
                Proc {
                    name: name.chars().filter(|c| !c.is_control()).collect(),
                    state: f.first()?.chars().next()?,
                    ticks: at(11)? + at(12)?,
                    rss_kib: at(21)? * page_kib,
                },
            ))
        })
        .collect()
}

/// The short container ID in a cgroup directory name such as `docker-<64 hex>.scope`.
fn container_id(name: &str) -> Option<&str> {
    let name = name.strip_suffix(".scope").unwrap_or(name);
    let id = name.rsplit('-').next()?;
    (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| &id[..12])
}

/// Walks the cgroup tree; Kubernetes nests containers a few levels deep.
fn containers(dir: &Path, depth: u8, out: &mut HashMap<String, Group>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if let Some(id) = entry.file_name().to_str().and_then(container_id) {
            let text = fs::read_to_string(entry.path().join("cpu.stat")).unwrap_or_default();
            let at = |key: &str| {
                text.lines()
                    .find_map(|l| l.strip_prefix(key)?.trim().parse().ok())
                    .unwrap_or(0)
            };
            out.insert(
                id.to_owned(),
                Group {
                    usage_usec: at("usage_usec "),
                    periods: at("nr_periods "),
                    throttled: at("nr_throttled "),
                },
            );
        } else if depth > 0 {
            containers(&entry.path(), depth - 1, out);
        }
    }
}

/// Reads one sample. `root` is `/` outside tests.
pub fn sample(root: &Path) -> Result<Sample> {
    let read = |p: &str| fs::read_to_string(root.join(p)).unwrap_or_default();
    let stat = fs::read_to_string(root.join("proc/stat")).context("cannot read /proc/stat")?;
    let mut s = Sample::default();
    for line in stat.lines() {
        if let Some(rest) = line.strip_prefix("cpu ") {
            // user nice system idle iowait irq softirq steal; guest time is already in user.
            let v = numbers(rest);
            let at = |i: usize| v.get(i).copied().unwrap_or(0);
            s.cpu = Cpu {
                total: v.iter().take(8).sum(),
                idle: at(3),
                iowait: at(4),
                softirq: at(6),
                steal: at(7),
            };
        } else if line.starts_with("cpu") {
            s.cpus += 1;
        } else if let Some(rest) = line.strip_prefix("ctxt ") {
            s.switches = rest.trim().parse().unwrap_or(0);
        }
    }
    for (name, file) in [
        ("cpu", "proc/pressure/cpu"),
        ("memory", "proc/pressure/memory"),
        ("io", "proc/pressure/io"),
    ] {
        let text = read(file);
        if !text.is_empty() {
            s.pressure.insert(name, pressure(&text));
        }
    }
    let field = |text: &str, key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|r| r.split_whitespace().next())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let mem = read("proc/meminfo");
    s.mem_total_kib = field(&mem, "MemTotal:");
    s.mem_available_kib = field(&mem, "MemAvailable:");
    let vm = read("proc/vmstat");
    s.swap_pages = field(&vm, "pswpin ") + field(&vm, "pswpout ");
    s.oom_kills = field(&vm, "oom_kill ");
    let net = read("proc/net/snmp");
    s.tcp_out = snmp(&net, "Tcp:", "OutSegs").unwrap_or(0);
    s.tcp_retrans = snmp(&net, "Tcp:", "RetransSegs").unwrap_or(0);
    s.softnet_dropped = read("proc/net/softnet_stat")
        .lines()
        .filter_map(|l| u64::from_str_radix(l.split_whitespace().nth(1)?, 16).ok())
        .sum();
    s.listen_drops = snmp(&read("proc/net/netstat"), "TcpExt:", "ListenDrops").unwrap_or(0);
    let number = |file: &str| read(file).trim().parse::<u64>().ok();
    s.conntrack = number("proc/sys/net/netfilter/nf_conntrack_count")
        .zip(number("proc/sys/net/netfilter/nf_conntrack_max"));
    containers(&root.join("sys/fs/cgroup"), 4, &mut s.groups);
    for line in read("proc/diskstats").lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let Some(&name) = f.get(2) else { continue };
        // Whole disks only; loop and RAM devices say nothing about the hardware.
        if name.starts_with("loop")
            || name.starts_with("ram")
            || name.starts_with("sr")
            || !root.join("sys/block").join(name).exists()
        {
            continue;
        }
        let at = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        s.disks.insert(
            name.to_owned(),
            Disk {
                ios: at(3) + at(7),
                io_ms_waited: at(6) + at(10),
                busy_ms: at(12),
                queue_ms: at(13),
            },
        );
    }
    // SAFETY: `sysconf` takes a plain constant and touches no memory.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1024) as u64;
    s.processes = processes(&root.join("proc"), page / 1024);
    Ok(s)
}

/// Times TCP connections to an address the user named.
pub fn probe(address: &str, attempts: u32) -> Result<Peer> {
    let target = address
        .to_socket_addrs()
        .with_context(|| format!("--peer needs HOST:PORT, got `{address}`"))?
        .next()
        .context("the peer name has no address")?;
    let mut times = Vec::new();
    for _ in 0..attempts {
        let start = Instant::now();
        if TcpStream::connect_timeout(&target, Duration::from_secs(2)).is_ok() {
            times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let jitter = (times.len() > 1).then(|| {
        times.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (times.len() - 1) as f64
    });
    let failed = attempts - times.len() as u32;
    times.sort_by(f64::total_cmp);
    Ok(Peer {
        address: address.to_owned(),
        attempts,
        failed,
        median_ms: times.get(times.len() / 2).copied(),
        jitter_ms: jitter,
    })
}

fn level(value: f64, warn: f64, problem: f64) -> Option<Level> {
    if value >= problem {
        Some(Level::Problem)
    } else if value >= warn {
        Some(Level::Warn)
    } else {
        None
    }
}

/// Compares two samples taken `seconds` apart.
pub fn analyse(a: &Sample, b: &Sample, seconds: f64, peer: Option<Peer>) -> Diagnosis {
    let seconds = seconds.max(0.001);
    let delta = |x: u64, y: u64| y.saturating_sub(x) as f64;
    let total = delta(a.cpu.total, b.cpu.total).max(1.0);
    let share = |x: u64, y: u64| 100.0 * delta(x, y) / total;
    let idle = share(a.cpu.idle, b.cpu.idle);
    let iowait = share(a.cpu.iowait, b.cpu.iowait);
    let steal = share(a.cpu.steal, b.cpu.steal);
    let softirq = share(a.cpu.softirq, b.cpu.softirq);
    // From the counters, not `100 - others`: with no elapsed ticks nothing was busy.
    let busy = (100.0 * delta(a.cpu.total, b.cpu.total) / total - idle - iowait - steal).max(0.0);
    let available = 100.0 * b.mem_available_kib as f64 / b.mem_total_kib.max(1) as f64;
    let swap = delta(a.swap_pages, b.swap_pages) / seconds;
    let sent = delta(a.tcp_out, b.tcp_out);
    // With little traffic a single retransmit would look like a high rate.
    let retrans = (sent >= 200.0).then(|| 100.0 * delta(a.tcp_retrans, b.tcp_retrans) / sent);

    let mut disks: Vec<DiskRate> = b
        .disks
        .iter()
        .filter_map(|(name, now)| {
            let was = a.disks.get(name)?;
            let ios = delta(was.ios, now.ios);
            Some(DiskRate {
                name: name.clone(),
                iops: ios / seconds,
                wait_ms: delta(was.io_ms_waited, now.io_ms_waited) / ios.max(1.0),
                busy_percent: (delta(was.busy_ms, now.busy_ms) / (seconds * 10.0)).min(100.0),
                queue: delta(was.queue_ms, now.queue_ms) / (seconds * 1000.0),
            })
        })
        .collect();
    disks.sort_by(|x, y| x.name.cmp(&y.name));

    // SAFETY: `sysconf` takes a plain constant and touches no memory.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let all: Vec<TopProcess> = b
        .processes
        .iter()
        .map(|(&pid, now)| {
            // A process that started inside the window has no earlier sample.
            let before = a.processes.get(&pid).map_or(now.ticks, |p| p.ticks);
            TopProcess {
                pid,
                name: now.name.clone(),
                cpu_percent: 100.0 * delta(before, now.ticks) / hz / seconds,
                rss_mib: now.rss_kib / 1024,
            }
        })
        .collect();
    let mut top_cpu: Vec<TopProcess> = all
        .iter()
        .filter(|p| p.cpu_percent >= 1.0)
        .cloned()
        .collect();
    top_cpu.sort_by(|x, y| {
        y.cpu_percent
            .total_cmp(&x.cpu_percent)
            .then(x.pid.cmp(&y.pid))
    });
    top_cpu.truncate(5);
    let mut top_memory = all;
    top_memory.sort_by(|x, y| y.rss_mib.cmp(&x.rss_mib).then(x.pid.cmp(&y.pid)));
    top_memory.truncate(5);

    let mut top_containers: Vec<TopContainer> = b
        .groups
        .iter()
        .filter_map(|(id, now)| {
            let was = a.groups.get(id)?;
            let periods = delta(was.periods, now.periods);
            Some(TopContainer {
                id: id.clone(),
                cpu_percent: delta(was.usage_usec, now.usage_usec) / seconds / 10_000.0,
                throttled_percent: 100.0 * delta(was.throttled, now.throttled) / periods.max(1.0),
            })
        })
        .filter(|c| c.cpu_percent >= 1.0 || c.throttled_percent >= 1.0)
        .collect();
    top_containers.sort_by(|x, y| {
        y.cpu_percent
            .total_cmp(&x.cpu_percent)
            .then(x.id.cmp(&y.id))
    });

    let mut findings = Vec::new();
    let mut add = |area, level: Option<Level>, text: String, next| {
        if let Some(level) = level {
            findings.push(Finding {
                area,
                level,
                text,
                next,
            });
        }
    };
    add(
        "hypervisor",
        level(steal, 10.0, 25.0),
        format!("The hypervisor took {steal:.0}% of CPU time (steal)."),
        "Ask the hosting provider or move the server; no setting inside the guest can return this time.",
    );
    let stalled = |name: &str| b.pressure.get(name).copied().unwrap_or_default();
    let (cpu_some, _) = stalled("cpu");
    add(
        "cpu",
        level(busy, 80.0, 92.0).max(level(cpu_some, 25.0, 60.0)),
        format!("CPU busy {busy:.0}%, tasks waited for a CPU {cpu_some:.0}% of the time."),
        "Look at the processes using the most CPU.",
    );
    let (mem_some, mem_full) = stalled("memory");
    add(
        "memory",
        level(mem_some, 10.0, 30.0)
            .max(level(mem_full, 2.0, 10.0))
            .max(level(100.0 - available, 90.0, 95.0))
            .max(level(swap, 100.0, 1000.0)),
        format!(
            "{available:.0}% of memory available, {swap:.0} pages/s swapped, stalls {mem_some:.0}%."
        ),
        "Look at the largest processes; add memory or lower their limits.",
    );
    let killed = delta(a.oom_kills, b.oom_kills);
    add(
        "memory",
        (killed > 0.0).then_some(Level::Problem),
        format!("The kernel killed {killed:.0} process(es) for lack of memory."),
        "Read `journalctl -k` for the victim.",
    );
    let (io_some, _) = stalled("io");
    add(
        "disk",
        level(io_some, 20.0, 50.0).max(level(iowait, 20.0, 40.0)),
        format!("Tasks stalled on I/O {io_some:.0}% of the time, iowait {iowait:.0}%."),
        "Check which disk is slow and which processes write to it.",
    );
    for d in &disks {
        // The busy time undercounts on multi-queue devices: with asynchronous I/O (databases,
        // io_uring) a saturated disk can show 60% busy while hundreds of requests wait.
        if (d.busy_percent >= 80.0 || d.queue >= 8.0) && d.wait_ms >= 20.0 {
            add(
                "disk",
                Some(Level::Warn),
                format!(
                    "{} is busy {:.0}%, {:.0} requests wait on average and a request takes {:.0} ms.",
                    d.name, d.busy_percent, d.queue, d.wait_ms
                ),
                "Compare with what this kind of disk should deliver.",
            );
        }
    }
    if let Some(r) = retrans {
        add(
            "network",
            level(r, 2.0, 5.0),
            format!("{r:.1}% of TCP segments were sent again."),
            "Check the link and the path to the peers; `ss -ti` shows which connections.",
        );
    }
    let dropped = delta(a.softnet_dropped, b.softnet_dropped);
    add(
        "network",
        (dropped > 0.0).then_some(Level::Warn),
        format!("The kernel dropped {dropped:.0} incoming packets: its input queue was full."),
        "Check interrupt distribution before raising net.core.netdev_max_backlog.",
    );
    let refused = delta(a.listen_drops, b.listen_drops);
    add(
        "network",
        (refused > 0.0).then_some(Level::Warn),
        format!("{refused:.0} incoming connections were dropped at a full or slow listener."),
        "Find the listener with a full queue in `ss -ltn`; check that the program still accepts.",
    );
    if let Some((used, max)) = b.conntrack {
        let fill = 100.0 * used as f64 / max.max(1) as f64;
        add(
            "network",
            level(fill, 80.0, 95.0),
            format!("The connection tracking table is {fill:.0}% full ({used} of {max})."),
            "New connections fail when it is full; see net.netfilter.nf_conntrack_max.",
        );
    }
    for c in &top_containers {
        add(
            "containers",
            level(c.throttled_percent, 10.0, 50.0),
            format!(
                "Container {} was stopped by its CPU limit in {:.0}% of periods.",
                c.id, c.throttled_percent
            ),
            "Raise the limit or reduce the work; `docker ps` shows the name.",
        );
    }
    add(
        "interrupts",
        level(softirq, 15.0, 35.0),
        format!("{softirq:.0}% of CPU time went to soft interrupts."),
        "See /proc/softirqs for the source and whether one CPU does all the work.",
    );
    let switches = delta(a.switches, b.switches) / seconds;
    add(
        "scheduler",
        (switches / b.cpus.max(1) as f64 > 20000.0).then_some(Level::Info),
        format!("{switches:.0} context switches per second."),
        "Often many short-lived processes, such as frequent container health checks.",
    );
    let blocked = b.processes.values().filter(|p| p.state == 'D').count();
    add(
        "processes",
        (blocked >= 3).then_some(Level::Warn),
        format!("{blocked} processes are waiting in uninterruptible sleep."),
        "Usually slow storage or a hung network file system.",
    );
    if let Some(p) = &peer {
        add(
            "network",
            (p.failed > 0).then_some(Level::Warn),
            format!(
                "{} of {} connections to {} failed.",
                p.failed, p.attempts, p.address
            ),
            "Check that the peer listens and the path is stable.",
        );
    }
    // Stable sort: among equal levels the order above decides.
    findings.sort_by_key(|f| std::cmp::Reverse(f.level));
    top_containers.truncate(5);

    Diagnosis {
        seconds,
        cpus: b.cpus,
        cpu_busy_percent: busy,
        iowait_percent: iowait,
        steal_percent: steal,
        softirq_percent: softirq,
        switches_per_second: switches,
        memory_available_percent: available,
        swap_pages_per_second: swap,
        tcp_retransmit_percent: retrans,
        disks,
        top_cpu,
        top_memory,
        top_containers,
        peer,
        findings,
    }
}

/// Samples the host twice, `seconds` apart.
pub fn run(root: &Path, seconds: u64, peer: Option<&str>) -> Result<Diagnosis> {
    let first = sample(root)?;
    let start = Instant::now();
    let peer = peer.map(|p| probe(p, 10)).transpose()?;
    std::thread::sleep(Duration::from_secs(seconds).saturating_sub(start.elapsed()));
    let second = sample(root)?;
    Ok(analyse(
        &first,
        &second,
        start.elapsed().as_secs_f64(),
        peer,
    ))
}

impl Diagnosis {
    pub fn has_problem(&self) -> bool {
        self.findings.iter().any(|f| f.level == Level::Problem)
    }

    pub fn render(&self) -> String {
        let mut out = format!(
            "Diagnosis over {:.0} s on {} CPUs (read-only)\n\n",
            self.seconds, self.cpus
        );
        match self.findings.iter().find(|f| f.level > Level::Info) {
            Some(f) => out.push_str(&format!("Main bottleneck: {} — {}\n\n", f.area, f.text)),
            None => out.push_str("No bottleneck seen in this window. Repeat while it is slow.\n\n"),
        }
        for f in &self.findings {
            let tag = f.level.label().to_uppercase();
            out.push_str(&format!(
                "{tag:8} {:11} {}\n         Next: {}\n",
                f.area, f.text, f.next
            ));
        }
        out.push_str(&format!(
            "\nCPU busy {:.0}% · steal {:.0}% · iowait {:.0}% · softirq {:.0}% · {:.0} switches/s\n\
             Memory available {:.0}% · swap {:.0} pages/s · TCP retransmits {}\n",
            self.cpu_busy_percent,
            self.steal_percent,
            self.iowait_percent,
            self.softirq_percent,
            self.switches_per_second,
            self.memory_available_percent,
            self.swap_pages_per_second,
            self.tcp_retransmit_percent
                .map_or("too little traffic".into(), |r| format!("{r:.1}%")),
        ));
        for d in &self.disks {
            out.push_str(&format!(
                "Disk {}: {:.0} IOPS, {:.1} ms per request, busy {:.0}%, queue {:.1}\n",
                d.name, d.iops, d.wait_ms, d.busy_percent, d.queue
            ));
        }
        if let Some(p) = &self.peer {
            let ms = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.1} ms"));
            out.push_str(&format!(
                "Peer {}: connect {} (jitter {}), {} of {} failed\n",
                p.address,
                ms(p.median_ms),
                ms(p.jitter_ms),
                p.failed,
                p.attempts
            ));
        }
        if !self.top_containers.is_empty() {
            out.push_str("\nContainers (100% is one CPU):\n");
            for c in &self.top_containers {
                out.push_str(&format!(
                    "  {}  {:>5.0}%  limited in {:.0}% of periods\n",
                    c.id, c.cpu_percent, c.throttled_percent
                ));
            }
        }
        out.push_str("\nMost CPU:\n");
        if self.top_cpu.is_empty() {
            out.push_str("  no process used more than 1% of a CPU\n");
        }
        for p in &self.top_cpu {
            out.push_str(&format!(
                "  {:>7} {:>6.0}%  {}\n",
                p.pid, p.cpu_percent, p.name
            ));
        }
        out.push_str("Most memory:\n");
        for p in &self.top_memory {
            out.push_str(&format!(
                "  {:>7} {:>6} MiB  {}\n",
                p.pid, p.rss_mib, p.name
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    #[test]
    fn names_steal_as_the_main_bottleneck_and_finds_the_busy_process() {
        let a = host(&[
            (
                "proc/stat",
                "cpu  100 0 0 100 0 0 0 0 0 0\ncpu0 1\nctxt 10\n",
            ),
            ("proc/meminfo", "MemTotal: 1000 kB\nMemAvailable: 800 kB\n"),
            ("proc/net/snmp", "Tcp: OutSegs RetransSegs\nTcp: 1000 0\n"),
            (
                "proc/42/stat",
                "42 (my (odd) app) R 1 1 1 0 -1 0 0 0 0 0 100 100 0 0 20 0 1 0 5 100 512 0",
            ),
        ]);
        let first = sample(a.path()).unwrap();
        let b = host(&[
            (
                "proc/stat",
                "cpu  200 0 0 200 0 0 0 200 0 0\ncpu0 1\nctxt 20\n",
            ),
            ("proc/meminfo", "MemTotal: 1000 kB\nMemAvailable: 800 kB\n"),
            ("proc/net/snmp", "Tcp: OutSegs RetransSegs\nTcp: 2000 100\n"),
            (
                "proc/42/stat",
                "42 (my (odd) app) R 1 1 1 0 -1 0 0 0 0 0 300 100 0 0 20 0 1 0 5 100 512 0",
            ),
        ]);
        let second = sample(b.path()).unwrap();
        let d = analyse(&first, &second, 2.0, None);
        assert_eq!(d.steal_percent, 50.0);
        assert_eq!(d.cpu_busy_percent, 25.0);
        assert_eq!(d.tcp_retransmit_percent, Some(10.0));
        assert_eq!(d.findings[0].area, "hypervisor");
        assert!(d.has_problem());
        assert_eq!(d.top_cpu[0].name, "my (odd) app");
        assert!(d.render().contains("Main bottleneck: hypervisor"));
    }

    #[test]
    fn a_quiet_host_has_no_findings() {
        let root = host(&[
            ("proc/stat", "cpu  1 0 0 1 0 0 0 0\ncpu0 1\n"),
            ("proc/meminfo", "MemTotal: 1000 kB\nMemAvailable: 900 kB\n"),
        ]);
        let s = sample(root.path()).unwrap();
        let d = analyse(&s, &s, 1.0, None);
        assert!(d.findings.is_empty() && !d.has_problem());
        assert_eq!(d.tcp_retransmit_percent, None);
        assert!(d.render().contains("No bottleneck seen"));
        assert!(d.render().contains("no process used more than 1%"));
    }

    #[test]
    fn reports_a_throttled_container_and_a_full_connection_table() {
        let group = format!(
            "sys/fs/cgroup/system.slice/docker-{}.scope/cpu.stat",
            "ab".repeat(32)
        );
        let at = |usage: u64, throttled: u64| {
            host(&[
                ("proc/stat", "cpu  1 0 0 1 0 0 0 0\ncpu0 1\n"),
                ("proc/meminfo", "MemTotal: 1000 kB\nMemAvailable: 900 kB\n"),
                ("proc/sys/net/netfilter/nf_conntrack_count", "96\n"),
                ("proc/sys/net/netfilter/nf_conntrack_max", "100\n"),
                (
                    &group,
                    &format!("usage_usec {usage}\nnr_periods {usage}\nnr_throttled {throttled}\n"),
                ),
            ])
        };
        let (a, b) = (at(0, 0), at(1_000_000, 600_000));
        let d = analyse(
            &sample(a.path()).unwrap(),
            &sample(b.path()).unwrap(),
            1.0,
            None,
        );
        assert_eq!(d.top_containers[0].id, "abababababab");
        assert_eq!(d.top_containers[0].cpu_percent, 100.0);
        assert_eq!(d.top_containers[0].throttled_percent, 60.0);
        let areas: Vec<_> = d.findings.iter().map(|f| f.area).collect();
        assert_eq!(areas, ["network", "containers"]);
        assert!(d.render().contains("limited in 60%"));
    }

    #[test]
    fn a_long_disk_queue_is_a_bottleneck_even_when_busy_time_is_low() {
        // fio with libaio at depth 256 on a virtio disk: 57% busy, 258 requests in flight.
        let at = |ios: u64, wait: u64, busy: u64, queue: u64| {
            host(&[
                ("proc/stat", "cpu  1 0 0 1 0 0 0 0\ncpu0 1\n"),
                ("proc/meminfo", "MemTotal: 1000 kB\nMemAvailable: 900 kB\n"),
                (
                    "proc/diskstats",
                    &format!("8 0 sda 0 0 0 0 {ios} 0 0 {wait} 256 {busy} {queue} 0 0 0 0\n"),
                ),
                ("sys/block/sda/dev", "8:0\n"),
            ])
        };
        let (a, b) = (at(0, 0, 0, 0), at(60_000, 1_260_000, 2_850, 1_290_000));
        let d = analyse(
            &sample(a.path()).unwrap(),
            &sample(b.path()).unwrap(),
            5.0,
            None,
        );
        assert_eq!(d.disks[0].busy_percent, 57.0);
        assert_eq!(d.disks[0].queue, 258.0);
        assert_eq!(d.findings[0].area, "disk");
        assert!(d.render().contains("258 requests wait on average"));
        // A deep queue that is served fast (NVMe) is not a bottleneck.
        let (a, b) = (at(0, 0, 0, 0), at(600_000, 600_000, 2_850, 600_000));
        let d = analyse(
            &sample(a.path()).unwrap(),
            &sample(b.path()).unwrap(),
            5.0,
            None,
        );
        assert!(d.findings.is_empty());
    }

    #[test]
    fn probe_counts_connections_to_a_local_listener() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap().to_string();
        let peer = probe(&address, 3).unwrap();
        assert_eq!(peer.failed, 0);
        assert!(peer.median_ms.is_some() && peer.jitter_ms.is_some());
        assert!(probe("no-port", 1).is_err());
    }
}
