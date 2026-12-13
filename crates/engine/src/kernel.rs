//! Custom kernel workflow. Tunewright never compiles a kernel and never reboots the server.
//! Build on a SEPARATE machine, then: check -> install side by side -> one trial boot ->
//! measure -> promote (only with proof and typed consent). The old kernel stays the default
//! until promote, so a kernel that fails to start falls back to it on the next boot.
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
            (true, _) => "needs GRUB_DEFAULT=saved in /etc/default/grub and update-grub; Tunewright does not edit it".into(),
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

pub const TEMPLATES: [Template; 1] = [Template {
    profile: "low-latency",
    options: &[
        ("CONFIG_PREEMPT", "y"),
        ("CONFIG_HZ_1000", "y"),
        ("CONFIG_HZ", "1000"),
    ],
    why: "Full preemption and a 1000 Hz timer shorten the time a runnable task waits for the CPU.",
    risk: "Slightly lower raw throughput and more timer interrupts. Gains depend on the workload; measure before you promote.",
    source: "https://docs.kernel.org/admin-guide/kernel-parameters.html and Kconfig help for PREEMPT and HZ",
}];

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
            s.push_str(&format!("Kernel release will end in -tw-{}\n", t.profile));
            s
        }
        None => format!(
            "No kernel template for `{profile}`. A stock distribution kernel is enough for this purpose, so Tunewright does not suggest a rebuild.\n"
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

/// A bash script for a SEPARATE build machine. Tunewright only writes it; it never runs it.
pub fn build_script(profile: &str, version: &str) -> anyhow::Result<String> {
    let t = template(profile).ok_or_else(|| {
        anyhow::anyhow!("No kernel template for `{profile}`; a stock kernel is enough")
    })?;
    anyhow::ensure!(
        valid_version(version),
        "Kernel version must look like 6.12 or 6.12.3"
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
    Ok(format!(
        r#"#!/usr/bin/env bash
# Generated by Tunewright. RUN THIS ON A SEPARATE BUILD MACHINE, never on the production server.
# Usage: ./build-kernel.sh /path/to/config-of-the-target-kernel
set -euo pipefail
[[ $# == 1 && -f $1 ]] || {{ echo "give the config copied from the target server (tw kernel export-config)"; exit 2; }}
BASE_CONFIG=$(realpath "$1")
VER={version}
PROFILE={profile}
BASE=https://cdn.kernel.org/pub/linux/kernel/v{major}.x
mkdir -p tw-kernel-build && cd tw-kernel-build
curl -fLO "$BASE/linux-$VER.tar.xz"
curl -fLO "$BASE/linux-$VER.tar.sign"
unxz -k "linux-$VER.tar.xz"
# The signature covers the uncompressed tar. Keys come from kernel.org (web key directory).
gpg --auto-key-locate wkd --locate-keys torvalds@kernel.org gregkh@kernel.org
gpg --verify "linux-$VER.tar.sign" "linux-$VER.tar" || {{ echo "SIGNATURE CHECK FAILED - stop"; exit 1; }}
tar xf "linux-$VER.tar"
cd "linux-$VER"
cp "$BASE_CONFIG" .config
cat > tw-fragment.config <<'FRAGMENT'
{fragment}FRAGMENT
scripts/kconfig/merge_config.sh -m .config tw-fragment.config
# Distribution configs name key files that do not exist on a build machine.
scripts/config --disable SYSTEM_TRUSTED_KEYS --disable SYSTEM_REVOCATION_KEYS
make olddefconfig
{checks}make -j"$(nproc)" bindeb-pkg LOCALVERSION="-tw-$PROFILE"
cd ..
sha256sum linux-image-*-tw-"$PROFILE"_*.deb linux-headers-*-tw-"$PROFILE"_*.deb > SHA256SUMS
echo "Done. Copy the .deb files and SHA256SUMS to the server and run: sha256sum -c SHA256SUMS"
echo "If the server uses Secure Boot, sign the kernel and enroll your key before installing."
"#
    ))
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
    root.join("var/lib/tunewright/kernel/state.json")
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

/// `linux-image-6.12.3-tw-low-latency_6.12.3-1_amd64.deb` -> `6.12.3-tw-low-latency`
pub fn release_from_deb_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("linux-image-")?;
    let release = rest.split('_').next()?;
    let (_, profile) = release.split_once("-tw-")?;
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
            "Refused: only packages named linux-image-<version>-tw-<profile>_*.deb are accepted"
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

/// One trial boot: the next boot (only) uses the candidate. Tunewright does not reboot.
pub fn trial(
    root: &Path,
    release: &str,
    pre: &Preflight,
    sys: &dyn KernelSystem,
) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    let mut st = load_state(root).ok_or_else(|| {
        anyhow::anyhow!("No candidate kernel was installed with `tw kernel install`")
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
        "GRUB_DEFAULT is not `saved`, so the trial would not be one-time. Set GRUB_DEFAULT=saved in /etc/default/grub and run update-grub yourself; Tunewright does not edit it"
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
        Err(_) => b.push("No before/after measurement pair. Run `sudo tw kernel measure` while the candidate runs.".into()),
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

pub fn render_status(root: &Path, running: &str) -> String {
    match load_state(root) {
        None => {
            format!("Running kernel: {running}\nNo candidate kernel. Start with: tw kernel check\n")
        }
        Some(st) => format!(
            "Running kernel: {running}\nCandidate: {} ({})\n{}",
            st.candidate,
            st.state,
            match st.state.as_str() {
                "installed" => "Next: sudo tw kernel trial RELEASE, then reboot yourself.\n",
                "trial_requested" if st.candidate == running =>
                    "The trial boot worked. Next: sudo tw kernel measure, then sudo tw kernel promote.\n",
                "trial_requested" =>
                    "Trial requested. Reboot yourself; the next boot only will use the candidate.\n",
                "promoted" => "The candidate is the default. Undo with: sudo tw kernel revert\n",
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
        assert!(render_template("web").contains("stock distribution kernel is enough"));
        let s = build_script("low-latency", "6.12.3").unwrap();
        assert!(
            s.contains("SEPARATE BUILD MACHINE")
                && s.contains("gpg --verify")
                && s.contains("LOCALVERSION=\"-tw-$PROFILE\"")
        );
        assert!(s.contains("kernel/v6.x"));
        assert!(
            !s.contains("sudo") && !s.contains("dpkg -i") && !s.contains("grub"),
            "the script never installs or touches the boot loader"
        );
        assert!(build_script("low-latency", "6.12.3; rm -rf /").is_err());
        assert!(build_script("web", "6.12.3").is_err());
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
}
