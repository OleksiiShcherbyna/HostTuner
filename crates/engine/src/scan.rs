use std::{collections::BTreeMap, fs, path::Path};

#[derive(serde::Serialize, Debug, Clone, Default)]
pub struct HostScan {
    pub conflicts: crate::conflicts::Conflicts,
    pub os: Option<String>,
    pub supported_platform: bool,
    pub kernel: Option<String>,
    pub architecture: String,
    pub virtualization: Option<String>,
    pub cpu_model: Option<String>,
    pub cpu_count: Option<usize>,
    pub memory_total_kib: Option<u64>,
    pub disks: Vec<String>,
    pub mounts: Vec<String>,
    pub interfaces: Vec<String>,
    pub routes: Vec<String>,
    pub listening_ports: Vec<String>,
    pub listener_queues: Vec<ListenerQueue>,
    pub services: Option<Vec<String>>,
    pub firewall: Option<String>,
    pub cpu_mitigations: Option<String>,
    pub sysctls: BTreeMap<String, String>,
    pub cpu_governors: BTreeMap<String, String>,
    pub cpu_governor_options: BTreeMap<String, Vec<String>>,
    pub io_schedulers: BTreeMap<String, String>,
    pub io_scheduler_options: BTreeMap<String, Vec<String>>,
    pub disk_rotational: BTreeMap<String, bool>,
    pub irq_counts: BTreeMap<String, u64>,
    pub irqbalance_available: bool,
    pub listen_overflows: Option<u64>,
    pub listen_overflow_delta: Option<u64>,
    pub passive_opens_delta: Option<u64>,
    pub swap_total_kib: Option<u64>,
    pub swap_free_kib: Option<u64>,
    /// Pages swapped in during a short sample. Cumulative counters are not evidence.
    pub pswpin_delta: Option<u64>,
    pub pswpin_total: Option<u64>,
    /// Transparent Huge Pages mode, for example `madvise`.
    pub thp: Option<String>,
}

/// Evidence names a profile rule may require.
pub const KNOWN_EVIDENCE: [&str; 5] = [
    "bare-metal",
    "swap-pressure",
    "nvme",
    "database",
    "file-server",
];

impl HostScan {
    /// Unknown names fail closed: a rule that asks for evidence we cannot judge is not applied.
    pub fn evidence(&self, name: &str) -> bool {
        match name {
            "bare-metal" => self.supported_platform && self.virtualization.is_none(),
            "swap-pressure" => {
                let used = self
                    .swap_total_kib
                    .zip(self.swap_free_kib)
                    .is_some_and(|(total, free)| total > free);
                used && self.pswpin_delta.unwrap_or(0) > 0
            }
            "nvme" => self
                .io_scheduler_options
                .keys()
                .any(|d| d.starts_with("nvme")),
            "database" => self.listener_queues.iter().any(|l| {
                l.process.as_deref().is_some_and(|p| {
                    [
                        "postgres",
                        "postmaster",
                        "mysqld",
                        "mariadbd",
                        "mongod",
                        "redis-server",
                    ]
                    .contains(&p)
                })
            }),
            "file-server" => self.listener_queues.iter().any(|l| {
                [445, 2049, 21].contains(&l.port)
                    || l.process
                        .as_deref()
                        .is_some_and(|p| ["smbd", "vsftpd", "proftpd", "nfsd"].contains(&p))
            }),
            _ => false,
        }
    }

    pub fn unmet_evidence(&self, requires: &[String]) -> Vec<String> {
        requires
            .iter()
            .filter(|r| !self.evidence(r))
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ListenerQueue {
    pub address: String,
    pub port: u16,
    pub queued: u32,
    pub backlog_limit: u32,
    pub process: Option<String>,
    pub pid: Option<u32>,
}
impl ListenerQueue {
    pub fn at_capacity(&self) -> bool {
        self.backlog_limit > 0 && self.queued >= self.backlog_limit
    }
    pub fn attribution(&self) -> String {
        format!(
            "{}:{} process={} pid={} queue={}/{}",
            self.address,
            self.port,
            self.process.as_deref().unwrap_or("unknown"),
            self.pid
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unknown".into()),
            self.queued,
            self.backlog_limit
        )
    }
}

pub fn scan_host() -> HostScan {
    let mut scan = scan_from(Path::new("/"), Path::new("/proc"), Path::new("/sys"));
    let initial = scan.listen_overflows;
    let initial_passive = scan.passive_opens_delta;
    std::thread::sleep(std::time::Duration::from_millis(500));
    let later = read(Path::new("/proc/net/netstat"))
        .and_then(|data| parse_named_counter(&data, "TcpExt", "ListenOverflows"));
    scan.listen_overflow_delta = initial.zip(later).map(|(a, b)| b.saturating_sub(a));
    let later_passive = read(Path::new("/proc/net/snmp"))
        .and_then(|data| parse_named_counter(&data, "Tcp:", "PassiveOpens"));
    scan.passive_opens_delta = initial_passive
        .zip(later_passive)
        .map(|(a, b)| b.saturating_sub(a));
    scan.pswpin_delta = scan
        .pswpin_total
        .zip(read(Path::new("/proc/vmstat")).and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("pswpin ")?.trim().parse::<u64>().ok())
        }))
        .map(|(a, b)| b.saturating_sub(a));
    scan.listener_queues = fixed_command("/usr/bin/ss", &["-H", "-lntp"])
        .map(|out| parse_ss_listeners(&out))
        .unwrap_or_default();
    scan.services = fixed_command(
        "/usr/bin/systemctl",
        &[
            "list-units",
            "--type=service",
            "--state=running",
            "--no-legend",
            "--no-pager",
        ],
    )
    .map(|out| {
        out.lines()
            .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
            .collect()
    });
    scan.firewall = fixed_command("/usr/sbin/ufw", &["status"]).or_else(|| {
        fixed_command("/usr/sbin/nft", &["list", "ruleset"]).map(|rules| {
            if rules.trim().is_empty() {
                "nftables: no rules found".into()
            } else {
                "nftables: ruleset loaded".into()
            }
        })
    });
    scan
}

pub(crate) fn fixed_command(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn scan_from(root: &Path, proc_root: &Path, sys_root: &Path) -> HostScan {
    let mut s = HostScan {
        conflicts: crate::conflicts::Conflicts::inspect(root),
        architecture: std::env::consts::ARCH.into(),
        ..Default::default()
    };
    let os_release = read(root.join("etc/os-release")).unwrap_or_default();
    s.os = os_release
        .lines()
        .find(|l| l.starts_with("PRETTY_NAME="))
        .map(|l| unquote(&l[12..]));
    let os_id = os_release
        .lines()
        .find(|l| l.starts_with("ID="))
        .map(|l| unquote(&l[3..]));
    let version = os_release
        .lines()
        .find(|l| l.starts_with("VERSION_ID="))
        .map(|l| unquote(&l[11..]));
    s.supported_platform = supported_release(
        &s.architecture,
        os_id.as_deref().unwrap_or_default(),
        version.as_deref().unwrap_or_default(),
    );
    s.kernel = read(proc_root.join("sys/kernel/osrelease")).map(|x| x.trim().to_owned());
    let cpuinfo = read(proc_root.join("cpuinfo")).unwrap_or_default();
    s.cpu_model = cpuinfo
        .lines()
        .find(|l| l.starts_with("model name") || l.starts_with("Hardware"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_owned());
    s.cpu_count = Some(
        cpuinfo
            .lines()
            .filter(|l| l.starts_with("processor\t") || l.starts_with("processor :"))
            .count(),
    )
    .filter(|n| *n > 0);
    let meminfo = read(proc_root.join("meminfo")).unwrap_or_default();
    let meminfo_value = |key: &str| -> Option<u64> {
        meminfo
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
    };
    s.thp = read(sys_root.join("kernel/mm/transparent_hugepage/enabled")).and_then(|t| {
        let start = t.find('[')?;
        let end = t[start..].find(']')? + start;
        Some(t[start + 1..end].to_owned())
    });
    s.swap_total_kib = meminfo_value("SwapTotal:");
    s.swap_free_kib = meminfo_value("SwapFree:");
    s.pswpin_total = read(proc_root.join("vmstat")).and_then(|t| {
        t.lines()
            .find_map(|l| l.strip_prefix("pswpin ")?.trim().parse().ok())
    });
    s.memory_total_kib = meminfo
        .lines()
        .find(|l| l.starts_with("MemTotal:"))
        .and_then(|l| l.split_whitespace().nth(1)?.parse().ok());
    s.virtualization =
        detect_virtualization(root, &read(proc_root.join("cpuinfo")).unwrap_or_default());
    // On the live system the machine can be asked what it is; a test directory cannot.
    if root == Path::new("/") {
        s.virtualization = refine_virtualization(root, s.virtualization.take());
    }
    s.mounts = read(proc_root.join("self/mounts"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let p: Vec<_> = l.split_whitespace().collect();
            (p.len() >= 3).then(|| format!("{} {} ({})", p[1], p[2], p[0]))
        })
        .collect();
    s.interfaces = read(root.join("proc/net/dev"))
        .unwrap_or_default()
        .lines()
        .skip(2)
        .filter_map(|l| {
            l.split(':')
                .next()
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
        })
        .collect();
    s.disks = fs::read_dir(sys_root.join("block"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let sectors = read(sys_root.join("block").join(&name).join("size"))?
                .trim()
                .parse::<u64>()
                .ok()?;
            Some(format!("{name} ({} bytes)", sectors.saturating_mul(512)))
        })
        .collect();
    s.routes = parse_routes(&read(proc_root.join("net/route")).unwrap_or_default());
    s.listening_ports =
        parse_listeners(&read(proc_root.join("net/tcp")).unwrap_or_default(), "tcp")
            .into_iter()
            .chain(parse_listeners(
                &read(proc_root.join("net/tcp6")).unwrap_or_default(),
                "tcp6",
            ))
            .chain(parse_listeners(
                &read(proc_root.join("net/udp")).unwrap_or_default(),
                "udp",
            ))
            .collect();
    for key in [
        "net.core.somaxconn",
        "net.core.netdev_max_backlog",
        "vm.swappiness",
        "vm.nr_hugepages",
    ] {
        let path = root.join(format!("proc/sys/{}", key.replace('.', "/")));
        if let Some(v) = read(path) {
            s.sysctls.insert(key.into(), v.trim().into());
        }
    }
    for entry in fs::read_dir(root.join("sys/devices/system/cpu"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("cpu") || !name[3..].chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let cpu_path = entry.path().join("cpufreq");
        if let Some(value) = read(cpu_path.join("scaling_governor")) {
            s.cpu_governors.insert(name.clone(), value.trim().into());
        }
        if let Some(value) = read(cpu_path.join("scaling_available_governors")) {
            s.cpu_governor_options
                .insert(name, value.split_whitespace().map(str::to_owned).collect());
        }
    }
    for entry in fs::read_dir(sys_root.join("block"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let device = entry.file_name().to_string_lossy().into_owned();
        let device_path = entry.path();
        let removable = read(device_path.join("queue/removable"))
            .or_else(|| read(device_path.join("removable")));
        let size =
            read(device_path.join("size")).and_then(|value| value.trim().parse::<u64>().ok());
        // Optical/removable devices and empty virtual drives can expose a
        // scheduler node that disappears or rejects writes when no medium is present.
        if removable.as_deref().map(str::trim) != Some("0")
            || size.is_none_or(|sectors| sectors == 0)
        {
            continue;
        }
        let scheduler = entry.path().join("queue/scheduler");
        if let Some(value) = read(scheduler) {
            let active = value
                .split_whitespace()
                .find_map(|word| word.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
                .unwrap_or("");
            s.io_schedulers.insert(device.clone(), active.to_owned());
            s.io_scheduler_options.insert(
                device.clone(),
                value
                    .split_whitespace()
                    .map(|word| word.trim_matches(['[', ']']).to_owned())
                    .collect(),
            );
        }
        if let Some(value) = read(entry.path().join("queue/rotational")) {
            s.disk_rotational.insert(device, value.trim() == "1");
        }
    }
    s.irqbalance_available =
        root.join("usr/bin/irqbalance").exists() || root.join("usr/sbin/irqbalance").exists();
    s.irq_counts = parse_irq_counts(&read(proc_root.join("interrupts")).unwrap_or_default());
    let snmp = read(proc_root.join("net/netstat")).unwrap_or_default();
    s.listen_overflows = parse_named_counter(&snmp, "TcpExt", "ListenOverflows");
    let snmp = read(proc_root.join("net/snmp")).unwrap_or_default();
    s.passive_opens_delta = parse_named_counter(&snmp, "Tcp:", "PassiveOpens");
    let cmdline = read(proc_root.join("cmdline")).unwrap_or_default();
    if cmdline.contains("mitigations=off") {
        s.cpu_mitigations = Some("mitigations=off parameter detected".into());
    } else {
        s.cpu_mitigations = read(root.join("sys/devices/system/cpu/vulnerabilities/meltdown"))
            .map(|x| x.trim().to_owned());
    }
    s.firewall = None;
    s
}

/// Hypervisors as they name themselves in DMI (`sys_vendor`, `product_name`, `bios_vendor`).
const DMI_HYPERVISORS: &[(&str, &str)] = &[
    ("QEMU", "qemu"),
    ("KVM", "kvm"),
    ("VMware", "vmware"),
    ("VirtualBox", "virtualbox"),
    ("innotek", "virtualbox"),
    ("Microsoft Corporation Virtual Machine", "microsoft"),
    ("Xen", "xen"),
    ("Parallels", "parallels"),
    ("Apple Virtualization", "apple"),
    ("BHYVE", "bhyve"),
    ("Google Compute Engine", "google"),
    ("OpenStack", "openstack"),
    ("Amazon EC2", "amazon"),
];

/// The `hypervisor` CPU flag exists only on x86. On ARM64 (and when a hypervisor hides the
/// flag) DMI and the device tree are the remaining evidence; without them a VM would pass for
/// bare metal and unlock settings that are only safe on physical hardware.
fn detect_virtualization(root: &Path, cpuinfo: &str) -> Option<String> {
    if cpuinfo
        .lines()
        .any(|l| l.starts_with("flags") && l.split_whitespace().any(|f| f == "hypervisor"))
    {
        return Some("hypervisor detected (exact type unknown)".into());
    }
    if let Some(t) = read(root.join("sys/hypervisor/type")) {
        return Some(t.trim().to_owned());
    }
    let dmi = |f: &str| {
        read(root.join("sys/class/dmi/id").join(f))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let product = dmi("product_name");
    // AWS bare-metal instances report "Amazon EC2" with a product such as `m7g.metal`.
    if !product.ends_with(".metal") {
        let ids = format!(
            "{} {} {} {}",
            dmi("sys_vendor"),
            product,
            dmi("bios_vendor"),
            dmi("board_vendor")
        );
        if let Some((_, name)) = DMI_HYPERVISORS.iter().find(|(m, _)| ids.contains(m)) {
            return Some((*name).to_owned());
        }
    }
    if root.join("proc/device-tree/hypervisor").exists() {
        return Some("hypervisor detected (device tree)".into());
    }
    None
}

/// The name a person knows for what `systemd-detect-virt` or DMI call a hypervisor.
fn friendly_virtualization(id: &str) -> String {
    match id.to_ascii_lowercase().as_str() {
        "kvm" => "KVM",
        "qemu" => "QEMU (no KVM)",
        "vmware" => "VMware",
        "microsoft" => "Microsoft Hyper-V",
        "oracle" | "virtualbox" => "VirtualBox",
        "xen" => "Xen",
        "parallels" => "Parallels",
        "bhyve" => "bhyve (FreeBSD)",
        "apple" => "Apple Virtualization",
        "google" => "Google Compute Engine",
        "amazon" => "Amazon EC2 (Nitro)",
        "openstack" => "OpenStack",
        "acrn" => "ACRN",
        "zvm" => "IBM z/VM",
        "powervm" => "IBM PowerVM",
        "bochs" => "Bochs",
        "uml" => "User-mode Linux",
        other => return other.to_owned(),
    }
    .to_owned()
}

/// Hosting companies recognised by what the firmware says about the machine.
const PROVIDERS: &[(&str, &str)] = &[
    ("DigitalOcean", "DigitalOcean"),
    ("Hetzner", "Hetzner"),
    ("Vultr", "Vultr"),
    ("OVH", "OVHcloud"),
    ("Linode", "Linode (Akamai)"),
    ("Akamai", "Linode (Akamai)"),
    ("Scaleway", "Scaleway"),
    ("Alibaba", "Alibaba Cloud"),
    ("OracleCloud", "Oracle Cloud"),
    ("Contabo", "Contabo"),
    ("UpCloud", "UpCloud"),
    ("Amazon EC2", "Amazon EC2"),
    ("Google Compute Engine", "Google Cloud"),
    (
        "Microsoft Corporation Virtual Machine",
        "Microsoft Azure or Hyper-V",
    ),
    ("Proxmox", "Proxmox"),
    ("OpenStack", "OpenStack"),
];

fn provider(ids: &str) -> Option<&'static str> {
    PROVIDERS.iter().find(|(m, _)| ids.contains(m)).map(|p| p.1)
}

/// Joins what was found into one line, e.g. `KVM · DigitalOcean`. `generic` is what the cheap
/// checks gave; `asked` is the answer of `systemd-detect-virt`; `lscpu` is its hypervisor vendor.
fn describe_virtualization(
    generic: &str,
    asked: Option<&str>,
    lscpu_vendor: Option<&str>,
    dmi_ids: &str,
) -> String {
    let exact = asked
        .filter(|a| !a.is_empty() && *a != "none")
        .map(friendly_virtualization)
        .or_else(|| {
            lscpu_vendor
                .filter(|v| !v.is_empty())
                .map(friendly_virtualization)
        });
    let base = match exact {
        Some(name) => name,
        // The cheap checks may already know the name; a vague answer stays vague.
        None if generic.starts_with("hypervisor detected") => generic.to_owned(),
        None => friendly_virtualization(generic),
    };
    match provider(dmi_ids) {
        Some(p) if !base.contains(p) => format!("{base} · {p}"),
        _ => base,
    }
}

fn run_stdout(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn refine_virtualization(root: &Path, found: Option<String>) -> Option<String> {
    // A container is not bare metal either, and says so.
    if let Some(c) = run_stdout("systemd-detect-virt", &["--container"]).filter(|c| c != "none") {
        return Some(format!("container: {c}"));
    }
    let generic = found?;
    let asked = run_stdout("systemd-detect-virt", &["--vm"]);
    let vendor = run_stdout("lscpu", &[]).and_then(|t| {
        t.lines()
            .find_map(|l| l.strip_prefix("Hypervisor vendor:"))
            .map(|v| v.trim().to_owned())
    });
    let dmi = |f: &str| {
        read(root.join("sys/class/dmi/id").join(f))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let ids = format!(
        "{} {} {} {}",
        dmi("sys_vendor"),
        dmi("product_name"),
        dmi("bios_vendor"),
        dmi("board_vendor")
    );
    Some(describe_virtualization(
        &generic,
        asked.as_deref(),
        vendor.as_deref(),
        &ids,
    ))
}

fn read(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok()
}
fn unquote(s: &str) -> String {
    s.trim().trim_matches('"').to_owned()
}
fn parse_listeners(data: &str, proto: &str) -> Vec<String> {
    data.lines()
        .skip(1)
        .filter_map(|l| {
            let p: Vec<_> = l.split_whitespace().collect();
            let addr = *p.get(1)?;
            let state = *p.get(3)?;
            let udp_bound =
                proto != "udp" || p.get(2).is_some_and(|remote| remote.ends_with(":0000"));
            if (proto == "udp" && udp_bound || proto != "udp" && state == "0A")
                && addr.contains(':')
            {
                Some(format!(
                    "{}/{}",
                    u16::from_str_radix(addr.rsplit(':').next()?, 16).ok()?,
                    proto
                ))
            } else {
                None
            }
        })
        .collect()
}
pub(crate) fn parse_named_counter(data: &str, header: &str, name: &str) -> Option<u64> {
    let mut lines = data.lines();
    while let Some(h) = lines.next() {
        let v = lines.next()?;
        if h.starts_with(header) && v.starts_with(header) {
            let names: Vec<_> = h.split_whitespace().collect();
            let vals: Vec<_> = v.split_whitespace().collect();
            let idx = names.iter().position(|n| *n == name)?;
            return vals.get(idx).and_then(|x| x.parse().ok());
        }
    }
    None
}
fn parse_routes(data: &str) -> Vec<String> {
    data.lines()
        .skip(1)
        .filter_map(|line| {
            let columns: Vec<_> = line.split_whitespace().collect();
            let iface = *columns.first()?;
            let destination = ipv4_from_proc_hex(columns.get(1)?)?;
            let gateway = ipv4_from_proc_hex(columns.get(2)?)?;
            Some(format!("{iface}: {destination} via {gateway}"))
        })
        .collect()
}
fn parse_irq_counts(data: &str) -> BTreeMap<String, u64> {
    data.lines()
        .filter_map(|line| {
            let (irq, rest) = line.split_once(':')?;
            let irq = irq.trim();
            if irq.is_empty() || !irq.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let total = rest
                .split_whitespace()
                .take_while(|v| v.chars().all(|c| c.is_ascii_digit()))
                .filter_map(|v| v.parse::<u64>().ok())
                .sum();
            Some((irq.to_owned(), total))
        })
        .collect()
}
pub fn parse_ss_listeners(data: &str) -> Vec<ListenerQueue> {
    data.lines()
        .filter_map(|line| {
            let columns: Vec<_> = line.split_whitespace().collect();
            if columns.first().copied()? != "LISTEN" {
                return None;
            }
            let queued = columns.get(1)?.parse().ok()?;
            let backlog_limit = columns.get(2)?.parse().ok()?;
            let address_port = *columns.get(3)?;
            let (address, port) = address_port.rsplit_once(':')?;
            let port = port.parse().ok()?;
            let process_info = columns.iter().find(|field| field.starts_with("users:("));
            let process = process_info
                .and_then(|field| field.split('"').nth(1))
                .map(str::to_owned);
            let pid = process_info
                .and_then(|field| field.split("pid=").nth(1))
                .and_then(|tail| tail.split(|ch: char| !ch.is_ascii_digit()).next())
                .and_then(|raw| raw.parse().ok());
            Some(ListenerQueue {
                address: address.trim_matches(['[', ']']).to_owned(),
                port,
                queued,
                backlog_limit,
                process,
                pid,
            })
        })
        .collect()
}
fn ipv4_from_proc_hex(raw: &str) -> Option<String> {
    let value = u32::from_str_radix(raw, 16).ok()?.to_le_bytes();
    Some(format!(
        "{}.{}.{}.{}",
        value[0], value[1], value[2], value[3]
    ))
}

/// Releases whose changes are made and checked: Ubuntu 24.04 and 26.04 LTS, 26.10 (an interim
/// release, supported by Canonical until July 2027), Debian 13.
/// Any other system gets diagnostics only.
pub fn supported_release(architecture: &str, id: &str, version: &str) -> bool {
    matches!(architecture, "x86_64" | "aarch64")
        && match id {
            "ubuntu" => {
                version.starts_with("24.04")
                    || version.starts_with("26.04")
                    || version.starts_with("26.10")
            }
            "debian" => version == "13",
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    #[test]
    fn supported_releases() {
        use super::supported_release as ok;
        assert!(ok("x86_64", "ubuntu", "24.04"));
        assert!(ok("aarch64", "ubuntu", "26.04"));
        assert!(ok("x86_64", "ubuntu", "26.10"));
        assert!(!ok("x86_64", "ubuntu", "27.04"));
        assert!(ok("x86_64", "debian", "13"));
        assert!(!ok("x86_64", "ubuntu", "22.04"));
        assert!(!ok("x86_64", "ubuntu", "25.10"));
        assert!(!ok("x86_64", "debian", "12"));
        assert!(!ok("riscv64", "ubuntu", "24.04"));
        assert!(!ok("x86_64", "fedora", "40"));
    }

    use super::*;
    #[test]
    fn virtualization_is_found_without_the_x86_cpu_flag() {
        let root = tempfile::tempdir().unwrap();
        let dmi = root.path().join("sys/class/dmi/id");
        fs::create_dir_all(&dmi).unwrap();
        // Bare metal: no flag, a real vendor.
        fs::write(dmi.join("sys_vendor"), "Ampere Computing\n").unwrap();
        assert_eq!(
            detect_virtualization(root.path(), "Features\t: fp asimd\n"),
            None
        );
        // ARM64 guest under QEMU: no `hypervisor` flag in /proc/cpuinfo.
        fs::write(dmi.join("sys_vendor"), "QEMU\n").unwrap();
        assert_eq!(
            detect_virtualization(root.path(), "Features\t: fp asimd\n").as_deref(),
            Some("qemu")
        );
        // A bare-metal cloud instance is not a VM.
        fs::write(dmi.join("sys_vendor"), "Amazon EC2\n").unwrap();
        fs::write(dmi.join("product_name"), "m7g.metal\n").unwrap();
        assert_eq!(detect_virtualization(root.path(), ""), None);
        fs::write(dmi.join("product_name"), "m7g.large\n").unwrap();
        assert_eq!(
            detect_virtualization(root.path(), "").as_deref(),
            Some("amazon")
        );
        // Hyper-V names itself across two DMI files, each ending in a newline.
        fs::write(dmi.join("sys_vendor"), "Microsoft Corporation\n").unwrap();
        fs::write(dmi.join("product_name"), "Virtual Machine\n").unwrap();
        assert_eq!(
            detect_virtualization(root.path(), "").as_deref(),
            Some("microsoft")
        );
        // The x86 flag still wins; a word inside another flag does not count.
        assert!(detect_virtualization(root.path(), "flags\t: fpu hypervisor\n").is_some());
        fs::write(dmi.join("sys_vendor"), "Dell Inc.\n").unwrap();
        fs::write(dmi.join("product_name"), "PowerEdge\n").unwrap();
        assert_eq!(
            detect_virtualization(root.path(), "flags\t: fpu nohypervisorx\n"),
            None
        );
    }
    #[test]
    fn the_hypervisor_gets_a_name_a_person_knows() {
        // The machine said kvm, firmware says DigitalOcean.
        assert_eq!(
            describe_virtualization(
                "hypervisor detected (exact type unknown)",
                Some("kvm"),
                None,
                "DigitalOcean Droplet DigitalOcean"
            ),
            "KVM · DigitalOcean"
        );
        // Only lscpu knows.
        assert_eq!(
            describe_virtualization(
                "hypervisor detected (exact type unknown)",
                None,
                Some("VMware"),
                ""
            ),
            "VMware"
        );
        // Nobody knows more: say what is known.
        assert_eq!(
            describe_virtualization(
                "hypervisor detected (exact type unknown)",
                Some("none"),
                None,
                ""
            ),
            "hypervisor detected (exact type unknown)"
        );
        // A name already found by DMI is only made readable.
        assert_eq!(
            describe_virtualization("microsoft", None, None, ""),
            "Microsoft Hyper-V"
        );
        assert_eq!(friendly_virtualization("oracle"), "VirtualBox");
    }
    #[test]
    fn listener_parser_keeps_only_listening_tcp_and_udp() {
        let d = "sl local_address rem_address st\n0: 00000000:1F90 00000000:0000 0A\n1: 00000000:0050 00000000:0000 01\n";
        assert_eq!(parse_listeners(d, "tcp"), vec!["8080/tcp"]);
    }
    #[test]
    fn netstat_parser_uses_header_names() {
        assert_eq!(
            parse_named_counter(
                "TcpExt SyncookiesSent ListenOverflows\nTcpExt 0 4\n",
                "TcpExt",
                "ListenOverflows"
            ),
            Some(4)
        );
    }
    #[test]
    fn tcp_counter_parser_uses_passive_open_header() {
        assert_eq!(
            parse_named_counter(
                "Tcp: ActiveOpens PassiveOpens\nTcp: 4 10\n",
                "Tcp:",
                "PassiveOpens"
            ),
            Some(10)
        );
    }
    #[test]
    fn parses_proc_route_gateway_byte_order() {
        assert_eq!(
            parse_routes("Iface Destination Gateway Flags\neth0 00000000 0101A8C0 0003\n"),
            vec!["eth0: 0.0.0.0 via 192.168.1.1"]
        );
    }
    #[test]
    fn ss_listener_parser_extracts_process_port_and_backlog_pressure() {
        let parsed = parse_ss_listeners(
            "LISTEN 128 128 0.0.0.0:443 0.0.0.0:* users:((\"nginx\",pid=321,fd=5))\n",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].port, 443);
        assert_eq!(parsed[0].process.as_deref(), Some("nginx"));
        assert_eq!(parsed[0].pid, Some(321));
        assert!(parsed[0].at_capacity());
    }

    #[test]
    fn fixture_scan_reads_host_facts_without_running_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for path in [
            "etc",
            "proc/sys/kernel",
            "proc/self",
            "proc/net",
            "proc/sys/net/core",
            "proc/sys/vm",
            "sys/block",
            "sys/block/vda/queue",
            "sys/devices/system/cpu/cpu0/cpufreq",
            "sys/devices/system/cpu/vulnerabilities",
            "usr/bin",
        ] {
            fs::create_dir_all(root.join(path)).unwrap();
        }
        fs::write(
            root.join("etc/os-release"),
            "PRETTY_NAME=\"Example Linux\"\n",
        )
        .unwrap();
        fs::write(root.join("proc/sys/kernel/osrelease"), "6.1-test\n").unwrap();
        fs::write(
            root.join("proc/cpuinfo"),
            "processor\t: 0\nmodel name\t: Test CPU\n",
        )
        .unwrap();
        fs::write(root.join("proc/meminfo"), "MemTotal:       2048 kB\n").unwrap();
        fs::write(root.join("proc/self/mounts"), "/dev/vda1 / ext4 rw 0 0\n").unwrap();
        fs::write(
            root.join("proc/net/dev"),
            "Inter-| Receive\n face |bytes\n lo: 0 0\n",
        )
        .unwrap();
        fs::write(root.join("proc/sys/net/core/somaxconn"), "128\n").unwrap();
        fs::write(root.join("proc/sys/vm/swappiness"), "60\n").unwrap();
        fs::write(root.join("proc/sys/vm/nr_hugepages"), "0\n").unwrap();
        fs::write(
            root.join("proc/interrupts"),
            "           CPU0 CPU1\n  0: 10 20 IO-APIC  timer\nNMI: 3 4 Non-maskable\n",
        )
        .unwrap();
        fs::write(
            root.join("sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
            "powersave\n",
        )
        .unwrap();
        fs::write(
            root.join("sys/devices/system/cpu/cpu0/cpufreq/scaling_available_governors"),
            "powersave performance\n",
        )
        .unwrap();
        fs::write(
            root.join("sys/block/vda/queue/scheduler"),
            "[mq-deadline] none\n",
        )
        .unwrap();
        fs::write(root.join("sys/block/vda/queue/rotational"), "0\n").unwrap();
        fs::write(root.join("sys/block/vda/removable"), "0\n").unwrap();
        fs::write(root.join("sys/block/vda/size"), "2048\n").unwrap();
        fs::create_dir_all(root.join("sys/block/sr0/queue")).unwrap();
        fs::write(
            root.join("sys/block/sr0/queue/scheduler"),
            "[mq-deadline] none\n",
        )
        .unwrap();
        fs::write(root.join("sys/block/sr0/queue/rotational"), "0\n").unwrap();
        fs::write(root.join("sys/block/sr0/removable"), "1\n").unwrap();
        fs::write(root.join("sys/block/sr0/size"), "0\n").unwrap();
        fs::write(root.join("usr/bin/irqbalance"), "").unwrap();
        let s = scan_from(root, &root.join("proc"), &root.join("sys"));
        assert_eq!(s.os.as_deref(), Some("Example Linux"));
        assert_eq!(s.kernel.as_deref(), Some("6.1-test"));
        assert_eq!(s.memory_total_kib, Some(2048));
        assert_eq!(
            s.sysctls.get("net.core.somaxconn").map(String::as_str),
            Some("128")
        );
        assert_eq!(s.mounts, vec!["/ ext4 (/dev/vda1)"]);
        assert_eq!(
            s.sysctls.get("vm.swappiness").map(String::as_str),
            Some("60")
        );
        assert_eq!(
            s.cpu_governors.get("cpu0").map(String::as_str),
            Some("powersave")
        );
        assert_eq!(
            s.cpu_governor_options.get("cpu0").unwrap(),
            &["powersave", "performance"]
        );
        assert_eq!(
            s.io_schedulers.get("vda").map(String::as_str),
            Some("mq-deadline")
        );
        assert_eq!(
            s.io_scheduler_options.get("vda").unwrap(),
            &["mq-deadline", "none"]
        );
        assert_eq!(s.disk_rotational.get("vda"), Some(&false));
        assert!(!s.io_schedulers.contains_key("sr0"));
        assert_eq!(s.irq_counts.get("0"), Some(&30));
        assert!(s.irqbalance_available);
    }
}
