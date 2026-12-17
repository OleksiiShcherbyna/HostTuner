//! Custom kernel workflow. HostTuner never reboots the server. The kernel is built either on a
//! SEPARATE machine (a script is written) or here, in the background at the lowest priority.
//! Then: baseline on the old kernel -> install side by side -> one trial boot -> measure ->
//! decide: promote when the measurement proves it is better, otherwise leave the old kernel the
//! default. The old kernel stays the default until promote, so a kernel that fails to start falls
//! back to it on the next boot.
use crate::apply::OperationLock;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Needed in /boot for one more kernel and its initramfs, at least.
const MIN_BOOT_MIB: u64 = 300;
const EFI_SECURE_BOOT: &str =
    "sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";

#[derive(Debug, Clone, Default)]
pub struct Preflight {
    pub running: String,
    pub installed: Vec<String>,
    pub boot_free_mib: Option<u64>,
    pub efi: bool,
    pub secure_boot: Option<bool>,
    pub has_update_initramfs: bool,
    pub has_grub_reboot: bool,
    pub grub_default_saved: Option<bool>,
    pub dkms: Vec<String>,
    pub virtualized: bool,
}

pub fn preflight(root: &Path, running: &str, dkms: Vec<String>, virtualized: bool) -> Preflight {
    let mut p = Preflight {
        running: running.into(),
        dkms,
        virtualized,
        ..Preflight::default()
    };
    if let Ok(entries) = fs::read_dir(root.join("boot")) {
        p.installed = entries
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_prefix("vmlinuz-")
                    .map(str::to_owned)
            })
            .collect();
        p.installed.sort();
    }
    p.boot_free_mib = free_mib(&root.join("boot"));
    p.efi = root.join("sys/firmware/efi").exists();
    p.secure_boot = fs::read(root.join(EFI_SECURE_BOOT))
        .ok()
        .and_then(|b| b.last().map(|v| *v == 1));
    p.has_update_initramfs = root.join("usr/sbin/update-initramfs").exists();
    p.has_grub_reboot = root.join("usr/sbin/grub-reboot").exists();
    p.grub_default_saved = fs::read_to_string(root.join("etc/default/grub"))
        .ok()
        .map(|t| {
            t.lines()
                .any(|l| l.trim().replace('"', "") == "GRUB_DEFAULT=saved")
        });
    p
}

fn free_mib(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0)
        .then(|| (st.f_bavail as u64).saturating_mul(st.f_frsize as u64) / (1024 * 1024))
}

pub fn gather(root: &Path) -> Preflight {
    let running = crate::scan::fixed_command("/usr/bin/uname", &["-r"]).unwrap_or_default();
    let dkms = crate::scan::fixed_command("/usr/sbin/dkms", &["status"])
        .map(|t| {
            t.lines()
                .map(str::to_owned)
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let virtualized = crate::scan_host().virtualization.is_some();
    preflight(root, &running, dkms, virtualized)
}

/// Things that stop an install. Empty means installing side by side is allowed.
pub fn blockers(p: &Preflight, deb_mib: u64, secure_boot_signed: bool) -> Vec<String> {
    let mut b = Vec::new();
    let need = MIN_BOOT_MIB.max(deb_mib.saturating_mul(4));
    match p.boot_free_mib {
        Some(free) if free < need => b.push(format!("/boot has {free} MiB free; {need} MiB are needed for another kernel and its initramfs. Remove old kernels with apt first.")),
        None => b.push("Could not read the free space in /boot.".into()),
        _ => {}
    }
    if !p.has_update_initramfs {
        b.push("update-initramfs is missing: the new kernel would have no initramfs and could not mount the disk.".into());
    }
    if p.secure_boot == Some(true) && !secure_boot_signed {
        b.push("Secure Boot is on. A kernel you built is not signed by your distribution and will be refused at boot unless you sign it and enroll your key (MOK). Pass --secure-boot-signed only after doing that.".into());
    }
    b
}

pub fn findings(p: &Preflight) -> Vec<String> {
    let mut f = vec![
        format!("Running kernel: {}", p.running),
        format!("Installed kernels: {}", if p.installed.is_empty() { "none found in /boot".into() } else { p.installed.join(", ") }),
        match p.boot_free_mib { Some(m) => format!("/boot free space: {m} MiB (at least {MIN_BOOT_MIB} needed)"), None => "/boot free space: unknown".into() },
        format!("Boot mode: {}", if p.efi { "UEFI" } else { "BIOS" }),
        format!("Secure Boot: {}", match p.secure_boot { Some(true) => "ON (own kernels must be signed)", Some(false) => "off", None => "unknown or not UEFI" }),
        format!("initramfs tools: {}", if p.has_update_initramfs { "present" } else { "MISSING" }),
        format!("One-time trial boot (grub-reboot): {}", match (p.has_grub_reboot, p.grub_default_saved) {
            (true, Some(true)) => "available".to_owned(),
            (true, _) => "needs GRUB_DEFAULT=saved in /etc/default/grub and update-grub; HostTuner does not edit it".into(),
            _ => "grub-reboot not found (a different boot loader?)".into(),
        }),
    ];
    if p.dkms.is_empty() {
        f.push("DKMS modules: none".into());
    } else {
        f.push(format!("DKMS modules: {} - they need the linux-headers package from the same build, or they will be missing on the new kernel", p.dkms.join("; ")));
    }
    if p.virtualized {
        f.push(
            "This is a virtual machine: a kernel trial here says little about real hardware."
                .into(),
        );
    }
    f
}

pub const LIMITS: &str = "WHAT AUTOMATIC FALLBACK DOES NOT COVER\n\
  - A kernel that starts but hangs later (no panic, no reboot). The server stays up but unusable; only a power cycle or a hardware watchdog helps.\n\
  - A kernel that boots but has no working network driver or breaks SSH. The one-time trial is spent, and getting back needs console access.\n\
  - A boot loader that fails before it can choose (damaged grub, Secure Boot refusing the kernel with no fallback entry).\n\
  - An initramfs without your disk or encryption drivers (drops to an emergency shell and waits).\n\
  - A reboot you cannot reach: without a console, IPMI or a cloud rescue mode, do not try a custom kernel.\n\
  Fallback only means: the old kernel stays the default, and the trial applies to ONE boot.\n";

// ----- templates and the build script -----

pub struct Template {
    pub profile: &'static str,
    pub options: &'static [(&'static str, &'static str)],
    pub why: &'static str,
    pub risk: &'static str,
    pub source: &'static str,
}

pub const TEMPLATES: [Template; 5] = [
    Template {
        profile: "low-latency",
        options: &[
            ("CONFIG_PREEMPT", "y"),
            ("CONFIG_HZ_1000", "y"),
            ("CONFIG_HZ", "1000"),
        ],
        why: "Full preemption and a 1000 Hz timer shorten the time a runnable task waits for the CPU.",
        risk: "Slightly lower raw throughput and more timer interrupts. Gains depend on the workload; measure before you promote.",
        source: "https://docs.kernel.org/admin-guide/kernel-parameters.html and Kconfig help for PREEMPT and HZ",
    },
    Template {
        profile: "web",
        options: &[
            ("CONFIG_TCP_CONG_BBR", "y"),
            ("CONFIG_NET_SCH_FQ", "y"),
            ("CONFIG_DEFAULT_TCP_CONG", "\"bbr\""),
            ("CONFIG_HZ_250", "y"),
            ("CONFIG_HZ", "250"),
        ],
        why: "BBR with the fq scheduler keeps throughput steadier on lossy or long links; a 250 Hz timer is the usual server balance.",
        risk: "BBR shares a link differently from CUBIC; it can be worse on some paths. Measure before you promote.",
        source: "https://docs.kernel.org/networking/ip-sysctl.html (tcp_congestion_control) and the Kconfig help of TCP_CONG_BBR",
    },
    Template {
        profile: "database",
        options: &[
            ("CONFIG_PREEMPT_VOLUNTARY", "y"),
            ("CONFIG_HZ_250", "y"),
            ("CONFIG_HZ", "250"),
            ("CONFIG_TRANSPARENT_HUGEPAGE_MADVISE", "y"),
        ],
        why: "Voluntary preemption favours throughput over latency, which suits long queries; huge pages only for programs that ask for them, as most databases advise.",
        risk: "Latency of other programs on the same host can grow slightly. Measure before you promote.",
        source: "https://www.postgresql.org/docs/current/kernel-resources.html and https://docs.kernel.org/admin-guide/mm/transhuge.html",
    },
    Template {
        profile: "files",
        options: &[
            ("CONFIG_PREEMPT_VOLUNTARY", "y"),
            ("CONFIG_HZ_250", "y"),
            ("CONFIG_HZ", "250"),
            ("CONFIG_TCP_CONG_BBR", "y"),
            ("CONFIG_NET_SCH_FQ", "y"),
        ],
        why: "Throughput-first scheduling and BBR for many clients reading at once over different links.",
        risk: "BBR is not always better on a fast local network. Measure before you promote.",
        source: "https://docs.kernel.org/networking/ip-sysctl.html and the Kconfig help of PREEMPT_VOLUNTARY",
    },
    Template {
        profile: "blockchain",
        options: &[
            ("CONFIG_PREEMPT_VOLUNTARY", "y"),
            ("CONFIG_HZ_250", "y"),
            ("CONFIG_HZ", "250"),
            ("CONFIG_TCP_CONG_BBR", "y"),
            ("CONFIG_NET_SCH_FQ", "y"),
        ],
        why: "A node syncs a lot of data from many peers: throughput-first scheduling and BBR for peers on long links.",
        risk: "The effect depends on the client and the peers. Measure before you promote.",
        source: "https://docs.kernel.org/networking/ip-sysctl.html and the Kconfig help of PREEMPT_VOLUNTARY",
    },
];

pub fn template(profile: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.profile == profile)
}

pub fn render_template(profile: &str) -> String {
    match template(profile) {
        Some(t) => {
            let mut s = format!("KERNEL CONFIG TEMPLATE: {}\n\n", t.profile);
            for (k, v) in t.options {
                s.push_str(&format!("{k}={v}\n"));
            }
            s.push_str(&format!(
                "\nWhy: {}\nRisk: {}\nSource: {}\n",
                t.why, t.risk, t.source
            ));
            s.push_str(&format!(
                "Kernel release will end in -ht-{} (or your own name)\n",
                t.profile
            ));
            s
        }
        None => format!(
            "No kernel template for `{profile}`. A stock distribution kernel is enough for this purpose, so HostTuner does not suggest a rebuild.\n"
        ),
    }
}

fn valid_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    (parts.len() == 2 || parts.len() == 3)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The name in the release: a name the person chose, or the template's.
pub fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 24
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Where a kernel built here, and what it needs, are kept.
pub const WORK: &str = "var/lib/hosttuner/kernel";
/// Free space the build needs: the sources, the objects and the packages.
const BUILD_MIN_GIB: u64 = 25;
const BUILD_MIN_RAM_MIB: u64 = 1800;
const UNIT: &str = "hosttuner-kernel-build";

/// A bash script that builds the kernel. `local` is the one that runs on this server: it first
/// installs what a build needs and puts the packages where `install` finds them.
pub fn build_script(
    profile: &str,
    version: &str,
    name: Option<&str>,
    local: bool,
) -> anyhow::Result<String> {
    let t = template(profile).ok_or_else(|| {
        anyhow::anyhow!("No kernel template for `{profile}`; a stock kernel is enough")
    })?;
    anyhow::ensure!(
        valid_version(version),
        "Kernel version must look like 6.12 or 6.12.3"
    );
    let label = name.unwrap_or(profile);
    anyhow::ensure!(
        valid_label(label),
        "The name is small letters, digits and dashes, at most 24"
    );
    let major = version.split('.').next().unwrap();
    let fragment: String = t
        .options
        .iter()
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect();
    let checks: String = t
        .options
        .iter()
        .map(|(k, v)| {
            format!(
                "grep -qx '{k}={v}' .config || {{ echo \"{k} did not take effect\"; exit 1; }}\n"
            )
        })
        .collect();
    let (who, prepare, finish) = if local {
        (
            "# Generated by HostTuner. It runs on this server, in the background, at the lowest priority.",
            "export DEBIAN_FRONTEND=noninteractive\napt-get install -y --no-install-recommends build-essential bc bison flex libssl-dev libelf-dev libncurses-dev dwarves rsync kmod cpio gnupg xz-utils curl ca-certificates debhelper fakeroot\n",
            format!(
                "mkdir -p /{WORK}/out && rm -f /{WORK}/out/*.deb && cp linux-image-*-ht-\"$LABEL\"_*.deb linux-headers-*-ht-\"$LABEL\"_*.deb /{WORK}/out/\n"
            ),
        )
    } else {
        (
            "# Generated by HostTuner. RUN THIS ON A SEPARATE BUILD MACHINE, never on the production server.",
            "",
            String::new(),
        )
    };
    Ok(format!(
        r#"#!/usr/bin/env bash
{who}
# Usage: ./build-kernel.sh /path/to/config-of-the-target-kernel
set -euo pipefail
[[ $# == 1 && -f $1 ]] || {{ echo "give the config copied from the target server (ht kernel export-config)"; exit 2; }}
{prepare}BASE_CONFIG=$(realpath "$1")
VER={version}
LABEL={label}
BASE=https://cdn.kernel.org/pub/linux/kernel/v{major}.x
mkdir -p ht-kernel-build && cd ht-kernel-build
curl -fLO "$BASE/linux-$VER.tar.xz"
curl -fLO "$BASE/linux-$VER.tar.sign"
unxz -k "linux-$VER.tar.xz"
# The signature covers the uncompressed tar. Keys come from kernel.org (web key directory).
gpg --auto-key-locate wkd --locate-keys torvalds@kernel.org gregkh@kernel.org
gpg --verify "linux-$VER.tar.sign" "linux-$VER.tar" || {{ echo "SIGNATURE CHECK FAILED - stop"; exit 1; }}
tar xf "linux-$VER.tar"
cd "linux-$VER"
cp "$BASE_CONFIG" .config
cat > ht-fragment.config <<'FRAGMENT'
{fragment}FRAGMENT
scripts/kconfig/merge_config.sh -m .config ht-fragment.config
# Distribution configs name key files that do not exist on a build machine.
scripts/config --disable SYSTEM_TRUSTED_KEYS --disable SYSTEM_REVOCATION_KEYS
make olddefconfig
{checks}make -j"$(nproc)" bindeb-pkg LOCALVERSION="-ht-$LABEL"
cd ..
sha256sum linux-image-*-ht-"$LABEL"_*.deb linux-headers-*-ht-"$LABEL"_*.deb > SHA256SUMS
{finish}echo "Done. Copy the .deb files and SHA256SUMS to the server and run: sha256sum -c SHA256SUMS"
echo "If the server uses Secure Boot, sign the kernel and enroll your key before installing."
"#
    ))
}

fn root_path(root: &Path, rel: &str) -> PathBuf {
    root.join(rel)
}

/// What the background build is doing.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Build {
    /// `none`, `running`, `done` or `failed`.
    pub state: String,
    pub label: String,
    pub version: String,
    /// The last lines of what the build printed.
    pub log: Vec<String>,
    /// Packages that are ready to install.
    pub debs: Vec<String>,
}

fn build_meta(root: &Path) -> (String, String) {
    let text =
        fs::read_to_string(root_path(root, &format!("{WORK}/build.meta"))).unwrap_or_default();
    let mut it = text.split_whitespace();
    (
        it.next().unwrap_or_default().to_owned(),
        it.next().unwrap_or_default().to_owned(),
    )
}

pub fn build_status(root: &Path, unit_active: bool) -> Build {
    let (label, version) = build_meta(root);
    let log = fs::read_to_string(root_path(root, &format!("{WORK}/build.log"))).unwrap_or_default();
    let log: Vec<String> = log
        .lines()
        .rev()
        .take(14)
        .map(|l| l.chars().take(200).collect())
        .collect::<Vec<String>>()
        .into_iter()
        .rev()
        .collect();
    let mut debs: Vec<String> = fs::read_dir(root_path(root, &format!("{WORK}/out")))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| n.ends_with(".deb"))
        .collect();
    debs.sort();
    let exit = fs::read_to_string(root_path(root, &format!("{WORK}/build.exit")))
        .ok()
        .and_then(|t| t.trim().parse::<i32>().ok());
    let state = match (unit_active, exit) {
        (true, _) => "running",
        (false, Some(0)) if debs.iter().any(|d| d.starts_with("linux-image-")) => "done",
        (false, Some(_)) => "failed",
        (false, None) if label.is_empty() => "none",
        // Started, but neither running nor finished: it was stopped, or the server restarted.
        (false, None) => "failed",
    };
    Build {
        state: state.into(),
        label,
        version,
        log,
        debs: if state == "done" { debs } else { Vec::new() },
    }
}

fn memory_mib() -> Option<u64> {
    fs::read_to_string("/proc/meminfo")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()
        .map(|k| k / 1024)
}

/// What stops a build here. Empty means it may start.
pub fn build_blockers(
    root: &Path,
    running: &str,
    free_gib: Option<u64>,
    ram_mib: Option<u64>,
) -> Vec<String> {
    let mut b = Vec::new();
    if !root.join("usr/bin/apt-get").exists() || !root.join("usr/bin/dpkg-deb").exists() {
        b.push("Building packages here needs a Debian or Ubuntu server (apt and dpkg).".into());
    }
    if !root.join(format!("boot/config-{running}")).exists() {
        b.push(format!("/boot/config-{running} is missing: the build starts from the config of the kernel that runs now."));
    }
    match free_gib {
        Some(g) if g < BUILD_MIN_GIB => b.push(format!("{g} GiB are free; the build needs {BUILD_MIN_GIB} GiB. Free some space or build on another machine.")),
        None => b.push("Could not read the free space.".into()),
        _ => {}
    }
    match ram_mib {
        Some(m) if m < BUILD_MIN_RAM_MIB => b.push(format!("{m} MiB of memory; a build needs about {BUILD_MIN_RAM_MIB} MiB. Build on another machine.")),
        _ => {}
    }
    b
}

/// Starts the build in the background: its own unit, lowest CPU and disk priority, and one
/// core left free. Returns at once; `build_status` tells how it goes.
pub fn build_start(
    root: &Path,
    profile: &str,
    version: &str,
    name: Option<&str>,
) -> anyhow::Result<String> {
    let label = name.unwrap_or(profile).to_owned();
    let script = build_script(profile, version, name, true)?;
    let running = crate::scan::fixed_command("/usr/bin/uname", &["-r"]).unwrap_or_default();
    anyhow::ensure!(
        !unit_active(),
        "A kernel build is already running. Watch it with: ht kernel build-status"
    );
    let free = free_mib(&root.join("var/lib")).map(|m| m / 1024);
    let b = build_blockers(root, &running, free, memory_mib());
    anyhow::ensure!(b.is_empty(), "Refused:\n  - {}", b.join("\n  - "));
    let dir = root_path(root, WORK);
    fs::create_dir_all(dir.join("work"))?;
    fs::create_dir_all(dir.join("out"))?;
    for old in ["build.log", "build.exit"] {
        let _ = fs::remove_file(dir.join(old));
    }
    let script_path = dir.join(format!("build-{label}.sh"));
    fs::write(&script_path, script)?;
    let config = dir.join("work/target.config");
    fs::copy(root.join(format!("boot/config-{running}")), &config)
        .context("could not copy the config of the running kernel")?;
    fs::write(dir.join("build.meta"), format!("{label} {version}\n"))?;
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let quota = format!("CPUQuota={}%", cores.saturating_sub(1).max(1) * 100);
    let log = format!("StandardOutput=append:{}", dir.join("build.log").display());
    let err = format!("StandardError=append:{}", dir.join("build.log").display());
    let wrapper = format!(
        "bash '{}' '{}'; echo $? > '{}'",
        script_path.display(),
        config.display(),
        dir.join("build.exit").display()
    );
    let work = dir.join("work");
    run(
        "/usr/bin/systemd-run",
        &[
            &format!("--unit={UNIT}"),
            "--description=HostTuner kernel build",
            "--property=Nice=19",
            "--property=IOSchedulingClass=idle",
            &format!("--property={quota}"),
            &format!("--property={log}"),
            &format!("--property={err}"),
            &format!("--working-directory={}", work.display()),
            "/bin/bash",
            "-c",
            &wrapper,
        ],
    )?;
    Ok(format!(
        "The build of {label} ({version}) runs in the background; it takes from half an hour to several hours. The server stays usable."
    ))
}

fn unit_active() -> bool {
    Command::new("/usr/bin/systemctl")
        .args(["is-active", "--quiet", UNIT])
        .status()
        .is_ok_and(|s| s.success())
}

pub fn build_status_now(root: &Path) -> Build {
    build_status(root, unit_active())
}

/// Stops a running build.
pub fn build_stop() -> anyhow::Result<String> {
    anyhow::ensure!(unit_active(), "No build is running");
    run("/usr/bin/systemctl", &["stop", UNIT])?;
    Ok("The build was stopped.".into())
}

// ----- state, install, trial, promote -----

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct State {
    pub candidate: String,
    pub state: String,
    pub previous_default: Option<String>,
    pub trial_entry: Option<String>,
    pub trial_requested_unix: u64,
}

fn state_path(root: &Path) -> PathBuf {
    root.join("var/lib/hosttuner/kernel/state.json")
}
pub fn load_state(root: &Path) -> Option<State> {
    serde_json::from_slice(&fs::read(state_path(root)).ok()?).ok()
}
fn save_state(root: &Path, s: &State) -> anyhow::Result<()> {
    let p = state_path(root);
    fs::create_dir_all(p.parent().unwrap())?;
    fs::write(&p, serde_json::to_vec_pretty(s)?)?;
    Ok(())
}
fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Boot loader and package operations, faked in tests.
pub trait KernelSystem {
    fn deb_package(&self, deb: &Path) -> anyhow::Result<String>;
    fn dpkg_install(&self, deb: &Path) -> anyhow::Result<()>;
    fn saved_entry(&self) -> Option<String>;
    fn grub_reboot(&self, entry: &str) -> anyhow::Result<()>;
    fn grub_set_default(&self, entry: &str) -> anyhow::Result<()>;
    fn clear_next_entry(&self) -> anyhow::Result<()>;
}

pub struct RealKernelSystem;
fn run(program: &str, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new(program)
        .args(args)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .output()
        .with_context(|| format!("could not run {program}"))?;
    anyhow::ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
impl KernelSystem for RealKernelSystem {
    fn deb_package(&self, deb: &Path) -> anyhow::Result<String> {
        run(
            "/usr/bin/dpkg-deb",
            &["-f", &deb.to_string_lossy(), "Package"],
        )
    }
    fn dpkg_install(&self, deb: &Path) -> anyhow::Result<()> {
        run("/usr/bin/dpkg", &["-i", &deb.to_string_lossy()]).map(|_| ())
    }
    fn saved_entry(&self) -> Option<String> {
        let text = crate::scan::fixed_command("/usr/bin/grub-editenv", &["list"])
            .or_else(|| crate::scan::fixed_command("/usr/sbin/grub-editenv", &["list"]))?;
        text.lines()
            .find_map(|l| l.strip_prefix("saved_entry="))
            .map(str::to_owned)
    }
    fn grub_reboot(&self, entry: &str) -> anyhow::Result<()> {
        run("/usr/sbin/grub-reboot", &[entry]).map(|_| ())
    }
    fn grub_set_default(&self, entry: &str) -> anyhow::Result<()> {
        run("/usr/sbin/grub-set-default", &[entry]).map(|_| ())
    }
    fn clear_next_entry(&self) -> anyhow::Result<()> {
        run("/usr/bin/grub-editenv", &["-", "unset", "next_entry"]).map(|_| ())
    }
}

/// `linux-image-6.12.3-ht-low-latency_6.12.3-1_amd64.deb` -> `6.12.3-ht-low-latency`
pub fn release_from_deb_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("linux-image-")?;
    let release = rest.split('_').next()?;
    let (_, profile) = release
        .split_once("-ht-")
        .or_else(|| release.split_once("-tw-"))?;
    let ok = release
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-.+~".contains(&b))
        && !profile.is_empty()
        && profile
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && release.as_bytes()[0].is_ascii_digit();
    ok.then(|| release.to_owned())
}

/// Installs the package next to the current kernel. The default boot entry is not touched.
pub fn install(
    root: &Path,
    deb: &Path,
    secure_boot_signed: bool,
    pre: &Preflight,
    sys: &dyn KernelSystem,
) -> anyhow::Result<String> {
    let name = deb.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let release = release_from_deb_name(name).ok_or_else(|| {
        anyhow::anyhow!(
            "Refused: only packages named linux-image-<version>-ht-<name>_*.deb are accepted"
        )
    })?;
    anyhow::ensure!(
        release != pre.running,
        "Refused: that kernel is the one running now"
    );
    let package = sys.deb_package(deb)?;
    anyhow::ensure!(
        package == format!("linux-image-{release}"),
        "Refused: the package says it is `{package}`, not linux-image-{release}"
    );
    let size_mib = fs::metadata(deb)?.len() / (1024 * 1024);
    let b = blockers(pre, size_mib, secure_boot_signed);
    anyhow::ensure!(b.is_empty(), "Refused:\n  - {}", b.join("\n  - "));
    let _lock = OperationLock::acquire(root)?;
    sys.dpkg_install(deb)?;
    for file in [
        format!("boot/vmlinuz-{release}"),
        format!("boot/initrd.img-{release}"),
    ] {
        anyhow::ensure!(
            root.join(&file).exists(),
            "The package installed but /{file} is missing (initramfs was not built). Do not boot it. Remove it with apt."
        );
    }
    save_state(
        root,
        &State {
            candidate: release.clone(),
            state: "installed".into(),
            ..State::default()
        },
    )?;
    Ok(release)
}

/// Finds the GRUB menu entry id of a kernel in grub.cfg, with its submenu when it has one.
pub fn find_grub_entry(cfg: &str, release: &str) -> Option<String> {
    let needle = format!("'gnulinux-{release}-advanced-");
    let mut submenu: Option<String> = None;
    for line in cfg.lines() {
        let trimmed = line.trim_start();
        let indented = line.len() != trimmed.len();
        if trimmed.starts_with("submenu ") {
            submenu = quoted_id(trimmed, "'gnulinux-advanced-");
        } else if trimmed.starts_with("menuentry ")
            && line.contains(&needle)
            && !trimmed.contains("recovery mode")
        {
            let id = quoted_id(trimmed, &needle[..needle.len()])?;
            return Some(match (&submenu, indented) {
                (Some(s), true) => format!("{s}>{id}"),
                _ => id,
            });
        }
    }
    None
}

fn quoted_id(line: &str, start: &str) -> Option<String> {
    let from = line.find(start)? + 1;
    let to = line[from..].find('\'')? + from;
    Some(line[from..to].to_owned())
}

/// One trial boot: the next boot (only) uses the candidate. HostTuner does not reboot.
pub fn trial(
    root: &Path,
    release: &str,
    pre: &Preflight,
    sys: &dyn KernelSystem,
) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    let mut st = load_state(root).ok_or_else(|| {
        anyhow::anyhow!("No candidate kernel was installed with `ht kernel install`")
    })?;
    anyhow::ensure!(
        st.candidate == release && matches!(st.state.as_str(), "installed" | "trial_requested"),
        "`{release}` is not the installed candidate"
    );
    anyhow::ensure!(release != pre.running, "The candidate is already running");
    anyhow::ensure!(
        pre.has_grub_reboot,
        "grub-reboot was not found; a one-time trial boot is not possible here"
    );
    anyhow::ensure!(
        pre.grub_default_saved == Some(true),
        "GRUB_DEFAULT is not `saved`, so the trial would not be one-time. Set GRUB_DEFAULT=saved in /etc/default/grub and run update-grub yourself; HostTuner does not edit it"
    );
    let cfg = fs::read_to_string(root.join("boot/grub/grub.cfg"))
        .context("could not read /boot/grub/grub.cfg")?;
    let entry = find_grub_entry(&cfg, release).ok_or_else(|| {
        anyhow::anyhow!("The kernel {release} has no entry in grub.cfg; run update-grub")
    })?;
    st.previous_default = sys.saved_entry();
    anyhow::ensure!(
        st.previous_default.is_some(),
        "Could not read the current default boot entry (grub-editenv)"
    );
    sys.grub_reboot(&entry)?;
    st.state = "trial_requested".into();
    st.trial_entry = Some(entry.clone());
    st.trial_requested_unix = now_unix();
    save_state(root, &st)?;
    Ok(entry)
}

pub fn abandon(root: &Path, sys: &dyn KernelSystem) -> anyhow::Result<()> {
    let _lock = OperationLock::acquire(root)?;
    sys.clear_next_entry()?;
    if let Some(mut st) = load_state(root) {
        st.state = "abandoned".into();
        save_state(root, &st)?;
    }
    Ok(())
}

/// Why the candidate may not become the default yet. Empty means it may.
pub fn promote_blockers(root: &Path, running: &str) -> Vec<String> {
    let mut b = Vec::new();
    let Some(st) = load_state(root) else {
        return vec!["No candidate kernel is installed.".into()];
    };
    if !matches!(st.state.as_str(), "trial_requested" | "trial_booted") {
        b.push(format!(
            "The candidate is in state `{}`; run a trial boot first.",
            st.state
        ));
    }
    if st.candidate != running {
        b.push(format!(
            "The running kernel is {running}, not the candidate {}. Boot the trial first.",
            st.candidate
        ));
    }
    match crate::bench::load_pair(root) {
        Err(_) => b.push("No before/after measurement pair. Run `sudo ht kernel measure` while the candidate runs.".into()),
        Ok((before, after)) => {
            if after.kernel.as_deref() != Some(running) || before.kernel.as_deref() == Some(running) {
                b.push("The measurement pair is not baseline-on-old-kernel versus after-on-candidate.".into());
            }
            let data = crate::bench::chart_data(&before, &after);
            if !data.has_after || !data.issues.is_empty() {
                b.push(format!("The measurement is not confirmed: {}", data.issues.join("; ")));
            }
            let worse: Vec<_> = data.rows.iter().filter(|r| r.verdict == "worse").map(|r| r.name.clone()).collect();
            if !worse.is_empty() {
                b.push(format!("Worse than the old kernel: {}", worse.join(", ")));
            }
        }
    }
    b
}

/// Makes the candidate the default. Requires proof and consent; remembers how to go back.
pub fn promote(root: &Path, running: &str, sys: &dyn KernelSystem) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    let b = promote_blockers(root, running);
    anyhow::ensure!(b.is_empty(), "Refused:\n  - {}", b.join("\n  - "));
    let mut st = load_state(root).unwrap();
    let entry = st
        .trial_entry
        .clone()
        .ok_or_else(|| anyhow::anyhow!("No trial entry was recorded"))?;
    sys.grub_set_default(&entry)?;
    st.state = "promoted".into();
    save_state(root, &st)?;
    Ok(entry)
}

pub fn revert(root: &Path, sys: &dyn KernelSystem) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    let mut st = load_state(root).ok_or_else(|| anyhow::anyhow!("Nothing to revert"))?;
    anyhow::ensure!(
        st.state == "promoted",
        "The candidate was not made the default"
    );
    let prev = st
        .previous_default
        .clone()
        .ok_or_else(|| anyhow::anyhow!("The previous default was not recorded"))?;
    sys.grub_set_default(&prev)?;
    st.state = "reverted".into();
    save_state(root, &st)?;
    Ok(prev)
}

/// After the trial and the measurement: the candidate becomes the default when the numbers
/// prove it better; otherwise nothing changes, the old kernel stays the default, and the candidate
/// is marked rejected. Returns whether it was promoted, and the words to show.
pub fn decide(
    root: &Path,
    running: &str,
    sys: &dyn KernelSystem,
) -> anyhow::Result<(bool, String)> {
    let blockers = promote_blockers(root, running);
    let st =
        load_state(root).ok_or_else(|| anyhow::anyhow!("No candidate kernel is installed."))?;
    if blockers.is_empty() {
        let entry = promote(root, running, sys)?;
        return Ok((
            true,
            format!(
                "{} is better and is now the default ({entry}). Undo with: ht kernel revert",
                st.candidate
            ),
        ));
    }
    // Not proven better: the old kernel stays the default, the next boot goes back to it.
    let _lock = OperationLock::acquire(root)?;
    sys.clear_next_entry()?;
    let mut st = st;
    st.state = "rejected".into();
    save_state(root, &st)?;
    Ok((
        false,
        format!(
            "{} was not made the default:\n  - {}\nThe old kernel stays the default. Reboot to go back to it; remove the candidate with: ht kernel remove {}",
            st.candidate,
            blockers.join("\n  - "),
            st.candidate
        ),
    ))
}

/// Removes the candidate's packages. Not the kernel that runs, not the default.
pub fn remove_candidate(root: &Path, release: &str, running: &str) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    let st =
        load_state(root).ok_or_else(|| anyhow::anyhow!("No candidate kernel is installed."))?;
    anyhow::ensure!(
        st.candidate == release && (release.contains("-ht-") || release.contains("-tw-")),
        "`{release}` is not a kernel HostTuner installed"
    );
    anyhow::ensure!(
        release != running,
        "That kernel is running now; reboot into the old one first"
    );
    anyhow::ensure!(
        st.state != "promoted",
        "That kernel is the default; run `ht kernel revert` first"
    );
    anyhow::ensure!(
        release
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.+~".contains(&b)),
        "Unexpected release name"
    );
    run(
        "/usr/bin/apt-get",
        &[
            "purge",
            "-y",
            &format!("linux-image-{release}"),
            &format!("linux-headers-{release}"),
        ],
    )?;
    let mut st = st;
    st.state = "removed".into();
    save_state(root, &st)?;
    Ok(format!("{release} was removed."))
}

/// Everything the window needs to draw the steps.
pub fn overview(root: &Path) -> serde_json::Value {
    let pre = gather(root);
    let st = load_state(root);
    let baseline = crate::bench::load_baseline(root).ok();
    let pair = crate::bench::load_pair(root).ok();
    let blockers = match (&st, &pair) {
        (Some(_), Some(_)) => promote_blockers(root, &pre.running),
        _ => Vec::new(),
    };
    let free = free_mib(&root.join("var/lib")).map(|m| m / 1024);
    serde_json::json!({
        "running": pre.running,
        "installed": pre.installed,
        "candidate": st.as_ref().map(|s| s.candidate.clone()).unwrap_or_default(),
        "state": st.as_ref().map(|s| s.state.clone()).unwrap_or_default(),
        "baseline": baseline.is_some(),
        "measured": pair.is_some(),
        "blockers": blockers,
        "secure_boot": pre.secure_boot,
        "trial_ready": pre.has_grub_reboot && pre.grub_default_saved == Some(true),
        "can_build": build_blockers(root, &pre.running, free, memory_mib()),
        "virtualized": pre.virtualized,
        "build": build_status_now(root),
        "templates": TEMPLATES.iter().map(|t| serde_json::json!({
            "profile": t.profile, "why": t.why, "risk": t.risk, "options": t.options.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "findings": findings(&pre),
    })
}

pub fn render_status(root: &Path, running: &str) -> String {
    match load_state(root) {
        None => {
            format!("Running kernel: {running}\nNo candidate kernel. Start with: ht kernel check\n")
        }
        Some(st) => format!(
            "Running kernel: {running}\nCandidate: {} ({})\n{}",
            st.candidate,
            st.state,
            match st.state.as_str() {
                "installed" => "Next: sudo ht kernel trial RELEASE, then reboot yourself.\n",
                "trial_requested" if st.candidate == running =>
                    "The trial boot worked. Next: sudo ht kernel measure, then sudo ht kernel promote.\n",
                "trial_requested" =>
                    "Trial requested. Reboot yourself; the next boot only will use the candidate.\n",
                "promoted" => "The candidate is the default. Undo with: sudo ht kernel revert\n",
                _ => "",
            }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
        saved: Option<String>,
        package: String,
    }
    impl KernelSystem for Fake {
        fn deb_package(&self, _: &Path) -> anyhow::Result<String> {
            Ok(self.package.clone())
        }
        fn dpkg_install(&self, deb: &Path) -> anyhow::Result<()> {
            self.calls
                .borrow_mut()
                .push(format!("dpkg {}", deb.display()));
            Ok(())
        }
        fn saved_entry(&self) -> Option<String> {
            self.saved.clone()
        }
        fn grub_reboot(&self, e: &str) -> anyhow::Result<()> {
            self.calls.borrow_mut().push(format!("reboot {e}"));
            Ok(())
        }
        fn grub_set_default(&self, e: &str) -> anyhow::Result<()> {
            self.calls.borrow_mut().push(format!("default {e}"));
            Ok(())
        }
        fn clear_next_entry(&self) -> anyhow::Result<()> {
            self.calls.borrow_mut().push("clear".into());
            Ok(())
        }
    }

    const GRUB_CFG: &str = "menuentry 'Ubuntu' --class ubuntu $menuentry_id_option 'gnulinux-simple-abc' {\n}\nsubmenu 'Advanced options for Ubuntu' $menuentry_id_option 'gnulinux-advanced-abc' {\n\tmenuentry 'Ubuntu, with Linux 6.12.3-tw-low-latency' --class ubuntu $menuentry_id_option 'gnulinux-6.12.3-tw-low-latency-advanced-abc' {\n\t}\n\tmenuentry 'Ubuntu, with Linux 6.12.3-tw-low-latency (recovery mode)' $menuentry_id_option 'gnulinux-6.12.3-tw-low-latency-recovery-abc' {\n\t}\n\tmenuentry 'Ubuntu, with Linux 6.8.0-1' $menuentry_id_option 'gnulinux-6.8.0-1-advanced-abc' {\n\t}\n}\n";

    fn host(free: u64, secure: Option<bool>) -> Preflight {
        Preflight {
            running: "6.8.0-1".into(),
            boot_free_mib: Some(free),
            has_update_initramfs: true,
            has_grub_reboot: true,
            grub_default_saved: Some(true),
            secure_boot: secure,
            ..Preflight::default()
        }
    }

    #[test]
    fn deb_names_must_carry_the_tw_suffix() {
        assert_eq!(
            release_from_deb_name("linux-image-6.12.3-tw-low-latency_6.12.3-1_amd64.deb")
                .as_deref(),
            Some("6.12.3-tw-low-latency")
        );
        assert_eq!(
            release_from_deb_name("linux-image-6.12.3_1_amd64.deb"),
            None
        );
        assert_eq!(
            release_from_deb_name("linux-image-../x-tw-a_1_amd64.deb"),
            None
        );
        assert_eq!(
            release_from_deb_name("linux-headers-6.12.3-tw-a_1_amd64.deb"),
            None
        );
        assert_eq!(
            release_from_deb_name("linux-image-6.1-tw-Bad_1_amd64.deb"),
            None
        );
    }

    #[test]
    fn preflight_blocks_low_space_missing_initramfs_and_secure_boot() {
        assert!(blockers(&host(900, Some(false)), 100, false).is_empty());
        assert!(
            blockers(&host(200, Some(false)), 10, false)
                .iter()
                .any(|m| m.contains("/boot has 200 MiB"))
        );
        assert!(
            blockers(&host(900, Some(false)), 400, false)
                .iter()
                .any(|m| m.contains("1600 MiB are needed"))
        );
        assert!(
            blockers(&host(900, Some(true)), 10, false)
                .iter()
                .any(|m| m.contains("Secure Boot is on"))
        );
        assert!(blockers(&host(900, Some(true)), 10, true).is_empty());
        let mut p = host(900, None);
        p.has_update_initramfs = false;
        assert!(
            blockers(&p, 10, false)
                .iter()
                .any(|m| m.contains("update-initramfs"))
        );
        let mut p = host(900, None);
        p.boot_free_mib = None;
        assert!(
            !blockers(&p, 10, false).is_empty(),
            "unknown free space is not a pass"
        );
    }

    #[test]
    fn preflight_reads_boot_secure_boot_and_grub_settings_from_files() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "boot/vmlinuz-6.8.0-1",
            "boot/vmlinuz-6.8.0-2",
            "usr/sbin/update-initramfs",
            "usr/sbin/grub-reboot",
        ] {
            fs::create_dir_all(d.path().join(f).parent().unwrap()).unwrap();
            fs::write(d.path().join(f), "").unwrap();
        }
        fs::create_dir_all(d.path().join("sys/firmware/efi/efivars")).unwrap();
        fs::write(d.path().join(EFI_SECURE_BOOT), [6u8, 0, 0, 0, 1]).unwrap();
        fs::create_dir_all(d.path().join("etc/default")).unwrap();
        fs::write(d.path().join("etc/default/grub"), "GRUB_DEFAULT=saved\n").unwrap();
        let p = preflight(d.path(), "6.8.0-1", vec![], false);
        assert_eq!(p.installed, vec!["6.8.0-1", "6.8.0-2"]);
        assert_eq!(p.secure_boot, Some(true));
        assert!(p.efi && p.has_update_initramfs && p.has_grub_reboot);
        assert_eq!(p.grub_default_saved, Some(true));
        assert!(findings(&p).iter().any(|l| l.contains("Secure Boot: ON")));
    }

    #[test]
    fn grub_entry_ids_include_the_submenu_and_skip_recovery() {
        assert_eq!(
            find_grub_entry(GRUB_CFG, "6.12.3-tw-low-latency").unwrap(),
            "gnulinux-advanced-abc>gnulinux-6.12.3-tw-low-latency-advanced-abc"
        );
        assert_eq!(
            find_grub_entry(GRUB_CFG, "6.8.0-1").unwrap(),
            "gnulinux-advanced-abc>gnulinux-6.8.0-1-advanced-abc"
        );
        assert!(find_grub_entry(GRUB_CFG, "9.9").is_none());
    }

    #[test]
    fn template_and_script_cover_only_profiles_that_have_a_reason() {
        assert!(render_template("low-latency").contains("CONFIG_PREEMPT=y"));
        assert!(render_template("unknown").contains("stock distribution kernel is enough"));
        let s = build_script("low-latency", "6.12.3", None, false).unwrap();
        assert!(
            s.contains("SEPARATE BUILD MACHINE")
                && s.contains("gpg --verify")
                && s.contains("LOCALVERSION=\"-ht-$LABEL\"")
        );
        assert!(s.contains("kernel/v6.x"));
        assert!(
            !s.contains("sudo") && !s.contains("dpkg -i") && !s.contains("grub"),
            "the script never installs or touches the boot loader"
        );
        assert!(build_script("low-latency", "6.12.3; rm -rf /", None, false).is_err());
        assert!(build_script("common", "6.12.3", None, false).is_err());
        assert!(build_script("web", "6.12.3", Some("My Name"), false).is_err());
        let local = build_script("web", "6.12.3", Some("mine"), true).unwrap();
        assert!(
            local.contains("apt-get install")
                && local.contains("LABEL=mine")
                && !local.contains("grub")
        );
        let path = tempfile::tempdir().unwrap().keep().join("l.sh");
        fs::write(&path, &local).unwrap();
        assert!(
            Command::new("bash")
                .arg("-n")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.sh");
        fs::write(&path, &s).unwrap();
        assert!(
            Command::new("bash")
                .arg("-n")
                .arg(&path)
                .status()
                .unwrap()
                .success(),
            "script must parse"
        );
    }

    fn installed_root(entry_in_cfg: bool) -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("boot/grub")).unwrap();
        if entry_in_cfg {
            fs::write(d.path().join("boot/grub/grub.cfg"), GRUB_CFG).unwrap();
        }
        let deb = d
            .path()
            .join("linux-image-6.12.3-tw-low-latency_6.12.3-1_amd64.deb");
        fs::write(&deb, "x").unwrap();
        (d, deb)
    }

    #[test]
    fn install_is_side_by_side_checks_the_package_and_never_touches_grub() {
        let (d, deb) = installed_root(true);
        let sys = Fake {
            package: "linux-image-6.12.3-tw-low-latency".into(),
            ..Fake::default()
        };
        // The fake dpkg does not create files, so a missing initramfs is caught.
        let e = install(d.path(), &deb, false, &host(900, Some(false)), &sys).unwrap_err();
        assert!(
            e.to_string().contains("initrd.img-6.12.3-tw-low-latency")
                || e.to_string().contains("missing")
        );
        fs::write(d.path().join("boot/vmlinuz-6.12.3-tw-low-latency"), "").unwrap();
        fs::write(d.path().join("boot/initrd.img-6.12.3-tw-low-latency"), "").unwrap();
        let rel = install(d.path(), &deb, false, &host(900, Some(false)), &sys).unwrap();
        assert_eq!(rel, "6.12.3-tw-low-latency");
        assert!(
            sys.calls.borrow().iter().all(|c| c.starts_with("dpkg")),
            "only dpkg ran: {:?}",
            sys.calls.borrow()
        );
        assert_eq!(load_state(d.path()).unwrap().state, "installed");
        let wrong = Fake {
            package: "linux-image-other".into(),
            ..Fake::default()
        };
        assert!(
            install(d.path(), &deb, false, &host(900, Some(false)), &wrong)
                .unwrap_err()
                .to_string()
                .contains("says it is")
        );
        assert!(
            install(d.path(), &deb, false, &host(900, Some(true)), &sys).is_err(),
            "Secure Boot blocks"
        );
    }

    #[test]
    fn trial_is_one_time_and_needs_saved_default() {
        let (d, deb) = installed_root(true);
        for f in ["vmlinuz", "initrd.img"] {
            fs::write(d.path().join(format!("boot/{f}-6.12.3-tw-low-latency")), "").unwrap();
        }
        let sys = Fake {
            package: "linux-image-6.12.3-tw-low-latency".into(),
            saved: Some("gnulinux-simple-abc".into()),
            ..Fake::default()
        };
        install(d.path(), &deb, false, &host(900, None), &sys).unwrap();
        let mut p = host(900, None);
        p.grub_default_saved = Some(false);
        assert!(
            trial(d.path(), "6.12.3-tw-low-latency", &p, &sys)
                .unwrap_err()
                .to_string()
                .contains("GRUB_DEFAULT")
        );
        let entry = trial(d.path(), "6.12.3-tw-low-latency", &host(900, None), &sys).unwrap();
        assert!(entry.starts_with("gnulinux-advanced-abc>"));
        assert!(
            sys.calls
                .borrow()
                .iter()
                .any(|c| c == &format!("reboot {entry}"))
        );
        assert!(
            !sys.calls.borrow().iter().any(|c| c.starts_with("default")),
            "the default is untouched"
        );
        let st = load_state(d.path()).unwrap();
        assert_eq!(st.previous_default.as_deref(), Some("gnulinux-simple-abc"));
        assert!(trial(d.path(), "6.0-tw-other", &host(900, None), &sys).is_err());
    }

    #[test]
    fn promote_needs_the_candidate_running_and_a_clean_measurement() {
        let (d, _) = installed_root(true);
        let sys = Fake::default();
        assert!(
            promote(d.path(), "6.12.3-tw-low-latency", &sys)
                .unwrap_err()
                .to_string()
                .contains("No candidate")
        );
        save_state(
            d.path(),
            &State {
                candidate: "6.12.3-tw-low-latency".into(),
                state: "trial_requested".into(),
                trial_entry: Some("e1".into()),
                previous_default: Some("old".into()),
                trial_requested_unix: 1,
            },
        )
        .unwrap();
        let e = promote(d.path(), "6.8.0-1", &sys).unwrap_err().to_string();
        assert!(
            e.contains("not the candidate") && e.contains("No before/after"),
            "{e}"
        );
        let e = promote(d.path(), "6.12.3-tw-low-latency", &sys)
            .unwrap_err()
            .to_string();
        assert!(e.contains("No before/after"), "{e}");
        assert!(sys.calls.borrow().is_empty(), "grub untouched when refused");
    }

    #[test]
    fn revert_restores_the_recorded_default_only_after_promote() {
        let d = tempfile::tempdir().unwrap();
        let sys = Fake::default();
        assert!(revert(d.path(), &sys).is_err());
        save_state(
            d.path(),
            &State {
                candidate: "c".into(),
                state: "installed".into(),
                previous_default: Some("old".into()),
                ..State::default()
            },
        )
        .unwrap();
        assert!(revert(d.path(), &sys).is_err());
        save_state(
            d.path(),
            &State {
                candidate: "c".into(),
                state: "promoted".into(),
                previous_default: Some("old".into()),
                ..State::default()
            },
        )
        .unwrap();
        assert_eq!(revert(d.path(), &sys).unwrap(), "old");
        assert_eq!(sys.calls.borrow().last().unwrap(), "default old");
    }

    #[test]
    fn limits_text_names_the_hangs_that_fallback_cannot_fix() {
        assert!(
            LIMITS.contains("hangs later") && LIMITS.contains("no working network")
                || LIMITS.contains("breaks SSH")
        );
        assert!(LIMITS.contains("Secure Boot") && LIMITS.contains("initramfs"));
    }

    #[test]
    fn a_build_is_read_from_its_files() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(build_status(d.path(), false).state, "none");
        let w = d.path().join(WORK);
        fs::create_dir_all(w.join("out")).unwrap();
        fs::write(w.join("build.meta"), "mine 6.12.3\n").unwrap();
        assert_eq!(build_status(d.path(), true).state, "running");
        assert_eq!(build_status(d.path(), false).state, "failed");
        fs::write(w.join("build.exit"), "0\n").unwrap();
        assert_eq!(
            build_status(d.path(), false).state,
            "failed",
            "no package, no success"
        );
        fs::write(w.join("out/linux-image-6.12.3-ht-mine_1_amd64.deb"), "").unwrap();
        let b = build_status(d.path(), false);
        assert_eq!((b.state.as_str(), b.label.as_str()), ("done", "mine"));
        assert_eq!(b.debs.len(), 1);
    }

    #[test]
    fn names_are_plain_and_both_suffixes_are_known() {
        assert!(
            valid_label("my-kernel-2")
                && !valid_label("-a")
                && !valid_label("A")
                && !valid_label("a b")
        );
        assert_eq!(
            release_from_deb_name("linux-image-6.12.3-ht-mine_1_amd64.deb").as_deref(),
            Some("6.12.3-ht-mine")
        );
        assert!(build_blockers(Path::new("/nonexistent"), "6.8.0", Some(10), Some(900)).len() >= 3);
    }

    #[test]
    fn a_kernel_that_is_not_proven_better_is_rejected_and_the_old_one_stays() {
        let d = tempfile::tempdir().unwrap();
        let sys = Fake::default();
        save_state(
            d.path(),
            &State {
                candidate: "6.12.3-ht-a".into(),
                state: "trial_requested".into(),
                ..State::default()
            },
        )
        .unwrap();
        let (promoted, text) = decide(d.path(), "6.12.3-ht-a", &sys).unwrap();
        assert!(!promoted && text.contains("old kernel stays"));
        assert_eq!(load_state(d.path()).unwrap().state, "rejected");
        assert!(sys.calls.borrow().iter().all(|c| !c.starts_with("default")));
    }
}
