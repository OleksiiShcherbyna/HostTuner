//! Transactional application for the deliberately small sysctl allowlist.
//! Paths are rooted to permit isolated test fixtures; production passes `/`.
use crate::{
    Recommendation,
    network_guard::{RollbackGuard, SystemdGuard},
    tune::{Action, validate_action},
};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) struct OperationLock(fs::File);
impl OperationLock {
    pub(crate) fn acquire(root: &Path) -> anyhow::Result<Self> {
        let directory = root.join("var/lib/hosttuner");
        fs::create_dir_all(&directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
        }
        let path = directory.join("operation.lock");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            #[cfg(target_os = "linux")]
            {
                // SAFETY: the descriptor belongs to `file`, which is open for the whole call.
                let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
                anyhow::ensure!(
                    result == 0,
                    "Could not take the HostTuner lock: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
        Ok(Self(file))
    }
}
impl Drop for OperationLock {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: the descriptor belongs to the open lock file held by `self`.
            unsafe {
                libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}

pub(crate) const SWAP_FILE: &str = "91-tunewright-low-latency.conf";
pub(crate) const WEB_FILE: &str = "90-tunewright-web-listen-backlog.conf";
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Serialize, Deserialize)]
struct Transaction {
    id: String,
    state: String,
    deadline_unix: u64,
    entries: Vec<Entry>,
    /// Settings already undone one at a time, kept for the record.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    undone: Vec<Entry>,
}
#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    rule_id: String,
    key: String,
    old_runtime: String,
    old_config: Option<Vec<u8>>,
    old_config_mode: Option<u32>,
    config_existed: bool,
    #[serde(default)]
    installed: Option<String>,
    #[serde(default)]
    inode: Option<u64>,
}

pub fn apply(
    root: &Path,
    recommendations: &[Recommendation],
    confirmed: bool,
) -> anyhow::Result<String> {
    apply_with_guard(root, recommendations, confirmed, &SystemdGuard)
}

pub fn apply_with_guard(
    root: &Path,
    recommendations: &[Recommendation],
    confirmed: bool,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    apply_confirmed(root, recommendations, confirmed, false, guard)
}

pub fn apply_confirmed(
    root: &Path,
    recommendations: &[Recommendation],
    confirmed: bool,
    reboot_consent: bool,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    anyhow::ensure!(
        reboot_consent || !recommendations.iter().any(|r| r.reboot_required),
        "Separate consent is required for settings that need a reboot"
    );
    anyhow::ensure!(confirmed, "Changes require explicit confirmation");
    anyhow::ensure!(!recommendations.is_empty(), "The plan has no changes");
    let _lock = OperationLock::acquire(root)?;
    crate::bench::load_baseline(root)
        .map_err(|_| anyhow::anyhow!("Run `sudo ht bench` first for a baseline measurement"))?;
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let id = format!(
        "{epoch}-{}-{:010}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    );
    let tx_dir = root.join("var/lib/hosttuner/transactions");
    fs::create_dir_all(&tx_dir)?;
    let mut tx = Transaction {
        id: id.clone(),
        state: "prepared".into(),
        deadline_unix: epoch + 120,
        entries: Vec::new(),
        undone: Vec::new(),
    };

    let conflicts = crate::conflicts::Conflicts::inspect(root);
    let mut keys = std::collections::HashSet::new();

    for item in recommendations {
        anyhow::ensure!(keys.insert(&item.key), "Duplicate setting {}", item.key);
        validate_action(&action_for(&item.key, &item.proposed)?)?;
        let expected_id = match item.key.as_str() {
            "vm.swappiness" => "low-latency.swappiness".into(),
            "net.core.somaxconn" => "web.listen-backlog".into(),
            key if key.starts_with("cpu:") => format!("low-latency.cpu-governor.{}", &key[4..]),
            key => format!("low-latency.io-scheduler.{}", &key[6..]),
        };
        anyhow::ensure!(item.id == expected_id, "Incompatible key and rule");
        let old_runtime = read_runtime(root, &item.key)?;
        if old_runtime.trim() == item.proposed {
            anyhow::ensure!(
                recommendations.len() == 1,
                "The plan changed. Review it again"
            );
            anyhow::bail!("Settings are already applied; no changes needed");
        }
        anyhow::ensure!(
            old_runtime.trim() == item.current,
            "Value {} changed. Review the plan again",
            item.key
        );
        if let Some(reason) = conflicts.reason(&item.key) {
            anyhow::bail!("{} — {reason}", item.key);
        }
        let config = config_path(root, &item.id)?;
        if let Some(path) = &config {
            anyhow::ensure!(
                !path.try_exists()? && !path.is_symlink(),
                "File {} is already in use",
                path.display()
            );
        }
        tx.entries.push(Entry {
            rule_id: item.id.clone(),
            key: item.key.clone(),
            old_runtime,
            config_existed: false,
            old_config: None,
            old_config_mode: None,
            inode: None,
            installed: config.map(|_| format!("{} = {}\n", item.key, item.proposed)),
        });
    }
    save_transaction(&tx_dir, &tx)?;
    let needs_guard = recommendations
        .iter()
        .any(|item| item.key.starts_with("net."));
    let mut started = 0;
    let result = (|| {
        if needs_guard {
            guard.arm(&id)?;
        }
        for (index, item) in recommendations.iter().enumerate() {
            if let Some(config) = config_path(root, &item.id)? {
                use std::os::unix::fs::MetadataExt;
                // A hard link publishes the complete file only if the destination is absent.
                let staged = config.with_file_name(format!(".tw-{id}-{index}.tmp"));
                fs::create_dir_all(config.parent().unwrap())?;
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&staged)?;
                let publish = (|| -> anyhow::Result<()> {
                    file.write_all(tx.entries[index].installed.as_ref().unwrap().as_bytes())?;
                    tx.entries[index].inode = Some(file.metadata()?.ino());
                    save_transaction(&tx_dir, &tx)?;
                    file.sync_all()?;
                    fs::hard_link(&staged, &config)?;
                    started = index + 1;
                    Ok(())
                })();
                let removed = fs::remove_file(&staged);
                publish?;
                removed?;
                sync_dir(config.parent().unwrap())?;
            }
            started = index + 1;
            write_runtime(root, &item.key, &item.proposed)?;
            if root == Path::new("/") {
                anyhow::ensure!(
                    read_runtime(root, &item.key)?.trim() == item.proposed,
                    "The kernel did not keep {}",
                    item.key
                );
            }
        }
        tx.state = "applied".into();
        save_transaction(&tx_dir, &tx)
    })();
    if let Err(error) = result {
        tx.entries.truncate(started);
        let rollback_result = restore(root, &tx);
        tx.state = if rollback_result.is_ok() {
            "rolled_back_after_error"
        } else {
            "rollback_failed"
        }
        .into();
        save_transaction(&tx_dir, &tx)?;
        if let Err(undo) = rollback_result {
            anyhow::bail!(
                "{error:#}. Rollback did not finish: {undo:#}. Retry sudo ht rollback {id}"
            );
        }
        if needs_guard {
            let _ = guard.disarm(&id);
        }
        return Err(error.context("Apply was aborted. The original state was restored"));
    }
    Ok(id)
}

pub fn rollback(root: &Path, requested: &str) -> anyhow::Result<String> {
    rollback_with_guard(root, requested, &SystemdGuard)
}

pub fn rollback_with_guard(
    root: &Path,
    requested: &str,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    rollback_unlocked(root, requested, guard)
}

/// Undoes one setting of a finished transaction and leaves the others in place.
/// `only` is a key (`vm.swappiness`), a rule ID, or a rule ID prefix that covers per-CPU
/// and per-disk entries (`low-latency.cpu-governor`).
pub fn rollback_only(
    root: &Path,
    requested: &str,
    only: &str,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<(String, Vec<String>)> {
    let _lock = OperationLock::acquire(root)?;
    let dir = root.join("var/lib/hosttuner/transactions");
    let id = if requested == "latest" {
        latest_id(&dir)?
    } else {
        requested.to_owned()
    };
    anyhow::ensure!(safe_id(&id), "Invalid transaction ID");
    let path = dir.join(format!("{id}.json"));
    let bytes = fs::read(&path)
        .with_context(|| format!("could not read the transaction journal {}", path.display()))?;
    let mut tx: Transaction = serde_json::from_slice(&bytes)
        .with_context(|| format!("could not parse the transaction journal {}", path.display()))?;
    anyhow::ensure!(
        tx.state == "applied" || tx.state == "confirmed",
        "Only an applied transaction can be undone in part; undo all of it instead"
    );
    // The timer would later undo everything, so its network changes must be settled first.
    anyhow::ensure!(
        tx.state == "confirmed" || !tx.entries.iter().any(|e| e.key.starts_with("net.")),
        "Network changes await confirmation: run `ht confirm {id}` or undo the whole transaction"
    );
    let matches = |e: &Entry| {
        e.key == only || e.rule_id == only || e.rule_id.starts_with(&format!("{only}."))
    };
    let keys: Vec<String> = tx
        .entries
        .iter()
        .filter(|e| matches(e))
        .map(|e| e.key.clone())
        .collect();
    anyhow::ensure!(
        !keys.is_empty(),
        "Transaction {id} has no setting `{only}`. It has: {}",
        tx.entries
            .iter()
            .map(|e| e.key.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let (chosen, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut tx.entries)
        .into_iter()
        .partition(matches);
    let part = Transaction {
        id: tx.id.clone(),
        state: tx.state.clone(),
        deadline_unix: tx.deadline_unix,
        entries: chosen,
        undone: Vec::new(),
    };
    // On failure the journal is left as it was, so the whole transaction can still be undone.
    restore(root, &part)?;
    tx.entries = kept;
    tx.undone.extend(part.entries);
    if tx.entries.is_empty() {
        tx.state = "rolled_back".into();
        if keys.iter().any(|k| k.starts_with("net.")) {
            let _ = guard.disarm(&id);
        }
    }
    save_transaction(&dir, &tx)?;
    Ok((id, keys))
}

fn rollback_unlocked(
    root: &Path,
    requested: &str,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    let dir = root.join("var/lib/hosttuner/transactions");
    let id = if requested == "latest" {
        latest_id(&dir)?
    } else {
        requested.to_owned()
    };
    anyhow::ensure!(safe_id(&id), "Invalid transaction ID");
    let path = dir.join(format!("{id}.json"));
    let bytes = fs::read(&path)
        .with_context(|| format!("could not read the transaction journal {}", path.display()))?;
    let mut tx: Transaction = serde_json::from_slice(&bytes)
        .with_context(|| format!("could not parse the transaction journal {}", path.display()))?;
    anyhow::ensure!(
        tx.state == "applied"
            || tx.state == "prepared"
            || tx.state == "rollback_failed"
            || tx.state == "confirmed",
        "The transaction is not in a state that allows rollback"
    );
    restore(root, &tx)?;
    if tx.entries.iter().any(|entry| entry.key.starts_with("net.")) {
        let _ = guard.disarm(&id);
    }
    tx.state = "rolled_back".into();
    save_transaction(&dir, &tx)?;
    Ok(id)
}

pub fn confirm(root: &Path, requested: &str, guard: &dyn RollbackGuard) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    anyhow::ensure!(
        requested != "latest",
        "A transaction ID is required for confirmation"
    );
    anyhow::ensure!(safe_id(requested), "Invalid transaction ID");
    let path = root.join(format!("var/lib/hosttuner/transactions/{requested}.json"));
    let mut tx: Transaction = serde_json::from_slice(&fs::read(&path)?)?;
    anyhow::ensure!(
        tx.id == requested && (tx.state == "applied" || tx.state == "confirmed"),
        "The transaction was already cancelled or not found"
    );
    anyhow::ensure!(
        tx.entries.iter().any(|entry| entry.key.starts_with("net.")),
        "This transaction needs no network confirmation"
    );
    if tx.state == "applied" {
        anyhow::ensure!(
            now_unix() < tx.deadline_unix,
            "The confirmation window has expired; wait for the automatic rollback"
        );
        tx.state = "confirmed".into();
        save_transaction(path.parent().unwrap(), &tx)?;
    }
    guard.disarm(requested)?;
    Ok(requested.to_owned())
}

pub fn rollback_guard(
    root: &Path,
    requested: &str,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<bool> {
    rollback_guard_at(root, requested, guard, now_unix())
}

fn rollback_guard_at(
    root: &Path,
    requested: &str,
    guard: &dyn RollbackGuard,
    now: u64,
) -> anyhow::Result<bool> {
    let _lock = OperationLock::acquire(root)?;
    anyhow::ensure!(safe_id(requested), "Invalid transaction ID");
    let path = root.join(format!("var/lib/hosttuner/transactions/{requested}.json"));
    let tx: Transaction = serde_json::from_slice(&fs::read(path)?)?;
    anyhow::ensure!(
        tx.id == requested,
        "The transaction ID does not match the journal"
    );
    if now < tx.deadline_unix {
        return Ok(false);
    }
    if tx.state != "applied" && tx.state != "prepared" && tx.state != "rollback_failed" {
        return Ok(false);
    }
    rollback_unlocked(root, requested, guard)?;
    Ok(true)
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn restore(root: &Path, tx: &Transaction) -> anyhow::Result<()> {
    let mut errors = Vec::new();
    for entry in tx.entries.iter().rev() {
        if let Err(error) = write_runtime(root, &entry.key, &entry.old_runtime) {
            errors.push(format!("{}: {error}", entry.key));
        }
        // Restore the previous exact bytes at the same per-rule path.
        let config = match config_path(root, &entry.rule_id) {
            Ok(path) => path,
            Err(error) => {
                errors.push(format!("{} config: {error}", entry.rule_id));
                continue;
            }
        };
        if let Some(original_config) = config {
            if original_config.parent().is_some_and(Path::is_symlink)
                || original_config.is_symlink()
                || (original_config.exists()
                    && entry.installed.is_some()
                    && fs::metadata(&original_config)
                        .map(|m| std::os::unix::fs::MetadataExt::ino(&m))
                        .ok()
                        != entry.inode)
                || (original_config.exists()
                    && entry.installed.as_ref().is_some_and(|text| {
                        fs::read_to_string(&original_config).ok().as_ref() != Some(text)
                    }))
            {
                errors.push(format!(
                    "File {} was changed externally and was kept",
                    original_config.display()
                ));
                continue;
            }
            if entry.config_existed {
                if let Err(error) = atomic_write_with_mode(
                    &original_config,
                    entry.old_config.as_deref().unwrap_or_default(),
                    entry.old_config_mode.unwrap_or(0o600),
                ) {
                    errors.push(format!("{} config: {error}", entry.rule_id));
                }
            } else if original_config.exists() {
                if let Err(error) = fs::remove_file(&original_config) {
                    errors.push(format!("{} config: {error}", entry.rule_id));
                } else if let Err(error) = sync_dir(original_config.parent().unwrap()) {
                    errors.push(format!("{} config sync: {error}", entry.rule_id));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        anyhow::bail!("Could not fully restore: {}", errors.join("; "))
    }
}

fn runtime_path(root: &Path, key: &str) -> anyhow::Result<PathBuf> {
    let path = if let Some(sysctl) = key.strip_prefix("sysctl:") {
        sysctl_path(root, sysctl)?
    } else if let Some(cpu) = key.strip_prefix("cpu:") {
        anyhow::ensure!(
            cpu.strip_prefix("cpu")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "Invalid CPU"
        );
        root.join(format!(
            "sys/devices/system/cpu/{cpu}/cpufreq/scaling_governor"
        ))
    } else if let Some(device) = key.strip_prefix("block:") {
        anyhow::ensure!(
            !device.is_empty()
                && device
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.'),
            "Invalid device"
        );
        root.join(format!("sys/block/{device}/queue/scheduler"))
    } else {
        sysctl_path(root, key)?
    };
    Ok(path)
}
fn read_runtime(root: &Path, key: &str) -> anyhow::Result<String> {
    let value = fs::read_to_string(runtime_path(root, key)?)?;
    if key.starts_with("block:") {
        let active = value
            .split_whitespace()
            .find_map(|word| word.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
            .ok_or_else(|| anyhow::anyhow!("Active I/O scheduler not found"))?;
        Ok(active.to_owned())
    } else {
        Ok(value)
    }
}
fn sysctl_path(root: &Path, key: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        matches!(key, "net.core.somaxconn" | "vm.swappiness"),
        "Invalid sysctl"
    );
    Ok(root.join(format!("proc/sys/{}", key.replace('.', "/"))))
}
fn write_runtime(root: &Path, key: &str, value: &str) -> anyhow::Result<()> {
    let path = runtime_path(root, key)?;
    if root == Path::new("/") {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .with_context(|| format!("could not open runtime setting {}", path.display()))?;
        file.write_all(value.as_bytes())
            .with_context(|| format!("could not write runtime setting {}", path.display()))?;
        file.flush()
            .with_context(|| format!("could not flush runtime setting {}", path.display()))?;
    } else {
        // A regular file under an injected test/chroot root emulates a proc sysctl.
        fs::write(&path, value)
            .with_context(|| format!("could not write runtime setting {}", path.display()))?;
    }
    Ok(())
}
fn config_path(root: &Path, rule_id: &str) -> anyhow::Result<Option<PathBuf>> {
    let file = match rule_id {
        "web.listen-backlog" => WEB_FILE,
        "low-latency.swappiness" => SWAP_FILE,
        _ if rule_id.starts_with("low-latency.cpu-governor.cpu")
            || rule_id.starts_with("low-latency.io-scheduler.") =>
        {
            return Ok(None);
        }
        _ => anyhow::bail!("Invalid rule ID"),
    };
    Ok(Some(root.join("etc/sysctl.d").join(file)))
}

fn action_for(key: &str, value: &str) -> anyhow::Result<Action> {
    if let Some(cpu) = key.strip_prefix("cpu:") {
        Ok(Action::CpuGovernor {
            cpu: cpu.to_owned(),
            value: value.to_owned(),
        })
    } else if let Some(device) = key.strip_prefix("block:") {
        Ok(Action::IoScheduler {
            device: device.to_owned(),
            value: value.to_owned(),
        })
    } else {
        Ok(Action::Sysctl {
            key: key.to_owned(),
            value: value.to_owned(),
        })
    }
}
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}
fn latest_id(dir: &Path) -> anyhow::Result<String> {
    let mut items: Vec<_> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()?.to_str()? != "json" {
                return None;
            }
            let tx: Transaction = serde_json::from_slice(&fs::read(&p).ok()?).ok()?;
            (tx.state == "applied"
                || tx.state == "prepared"
                || tx.state == "rollback_failed"
                || tx.state == "confirmed")
                .then_some(tx.id)
        })
        .collect();
    items.sort();
    items
        .pop()
        .ok_or_else(|| anyhow::anyhow!("No transactions found"))
}
fn save_transaction(dir: &Path, tx: &Transaction) -> anyhow::Result<()> {
    atomic_write(
        &dir.join(format!("{}.json", tx.id)),
        &serde_json::to_vec_pretty(tx)?,
    )
}
fn atomic_write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    atomic_write_with_mode(path, bytes, 0o600)
}
fn atomic_write_with_mode(path: &Path, bytes: &[u8], mode: u32) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("The file has no parent directory"))?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(
        ".tw-{}-{}.tmp",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(fs::Permissions::from_mode(mode & 0o777))?;
    }
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&temp, path)?;
    sync_dir(parent)?;
    Ok(())
}
fn sync_dir(path: &Path) -> anyhow::Result<()> {
    fs::File::open(path)?.sync_all()?;
    Ok(())
}

/// Exact description of what applying one recommendation would touch, for dry runs.
pub fn describe_change(rec: &Recommendation) -> String {
    let runtime = match runtime_path(Path::new("/"), &rec.key) {
        Ok(p) => p.display().to_string(),
        Err(_) => "(not an allowed setting)".into(),
    };
    let persistent = match config_path(Path::new("/"), &rec.id) {
        Ok(Some(p)) => format!("writes {} so it survives a reboot", p.display()),
        Ok(None) => "runtime only: it is lost at the next reboot".into(),
        Err(_) => "(unknown rule)".into(),
    };
    format!(
        "{}: {} -> {}\n    writes {runtime}; {persistent}\n    undo: the old value is saved in the journal; `ht rollback ID` restores it{}",
        rec.key,
        rec.current,
        rec.proposed,
        if rec.reboot_required {
            "\n    needs a manual reboot"
        } else {
            ""
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fixture() -> (tempfile::TempDir, Recommendation) {
        let root = tempfile::tempdir().unwrap();
        let scan = crate::HostScan {
            architecture: "x86_64".into(),
            ..Default::default()
        };
        crate::bench::store_baseline(root.path(), &crate::bench::measure(&scan)).unwrap();
        let sysctl = root.path().join("proc/sys/net/core/somaxconn");
        fs::create_dir_all(sysctl.parent().unwrap()).unwrap();
        fs::write(&sysctl, "128\n").unwrap();
        let recommendation = recommendation();
        (root, recommendation)
    }

    fn recommendation() -> Recommendation {
        Recommendation {
            id: "web.listen-backlog".into(),
            key: "net.core.somaxconn".into(),
            current: "128".into(),
            proposed: "4096".into(),
            summary: "increase queue".into(),
            expected_effect: "may help bursts".into(),
            risk: "resource use".into(),
            reboot_required: false,
            service_restart: Some("web service".into()),
            evidence: "fixture counter delta".into(),
        }
    }

    #[test]
    fn apply_and_rollback_in_disposable_ci_fixture() {
        if std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() != Ok("1") {
            return;
        }
        let (root, recommendation) = fixture();
        let guard = NoopGuard;
        let id = apply_with_guard(
            root.path(),
            std::slice::from_ref(&recommendation),
            true,
            &guard,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/net/core/somaxconn")).unwrap(),
            "4096"
        );
        let config = root
            .path()
            .join("etc/sysctl.d/90-tunewright-web-listen-backlog.conf");
        assert_eq!(
            fs::read_to_string(&config).unwrap(),
            "net.core.somaxconn = 4096\n"
        );
        assert_eq!(
            fs::metadata(
                root.path()
                    .join(format!("var/lib/hosttuner/transactions/{id}.json"))
            )
            .unwrap()
            .permissions()
            .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            rollback_with_guard(root.path(), "latest", &guard).unwrap(),
            id
        );
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/net/core/somaxconn")).unwrap(),
            "128\n"
        );
        assert!(!config.exists());
    }

    #[test]
    fn apply_requires_confirmation_and_is_idempotent_in_ci_fixture() {
        if std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() != Ok("1") {
            return;
        }
        let (root, recommendation) = fixture();
        assert!(apply(root.path(), std::slice::from_ref(&recommendation), false).is_err());
        let guard = NoopGuard;
        let id = apply_with_guard(
            root.path(),
            std::slice::from_ref(&recommendation),
            true,
            &guard,
        )
        .unwrap();
        assert!(
            apply_with_guard(
                root.path(),
                std::slice::from_ref(&recommendation),
                true,
                &guard
            )
            .is_err()
        );
        rollback_with_guard(root.path(), &id, &guard).unwrap();
        assert!(
            apply_with_guard(
                root.path(),
                std::slice::from_ref(&recommendation),
                true,
                &guard
            )
            .is_ok()
        );
    }

    #[test]
    fn low_latency_sysctl_and_sysfs_changes_restore_exact_original_values_in_ci_fixture() {
        if !mutation_tests_enabled() {
            return;
        }
        let (root, _) = fixture();
        let swappiness = root.path().join("proc/sys/vm/swappiness");
        fs::create_dir_all(swappiness.parent().unwrap()).unwrap();
        fs::write(&swappiness, "60\n").unwrap();
        let governor = root
            .path()
            .join("sys/devices/system/cpu/cpu0/cpufreq/scaling_governor");
        fs::create_dir_all(governor.parent().unwrap()).unwrap();
        fs::write(&governor, "powersave\n").unwrap();
        let scheduler = root.path().join("sys/block/vda/queue/scheduler");
        fs::create_dir_all(scheduler.parent().unwrap()).unwrap();
        fs::write(&scheduler, "[mq-deadline] none\n").unwrap();
        let recommendations = vec![
            Recommendation {
                id: "low-latency.swappiness".into(),
                key: "vm.swappiness".into(),
                current: "60".into(),
                proposed: "10".into(),
                summary: "swap".into(),
                expected_effect: "unknown".into(),
                risk: "memory".into(),
                reboot_required: false,
                service_restart: None,
                evidence: "fixture".into(),
            },
            Recommendation {
                id: "low-latency.cpu-governor.cpu0".into(),
                key: "cpu:cpu0".into(),
                current: "powersave".into(),
                proposed: "performance".into(),
                summary: "governor".into(),
                expected_effect: "not measured in VM".into(),
                risk: "power".into(),
                reboot_required: false,
                service_restart: None,
                evidence: "available option".into(),
            },
            Recommendation {
                id: "low-latency.io-scheduler.vda".into(),
                key: "block:vda".into(),
                current: "mq-deadline".into(),
                proposed: "none".into(),
                summary: "scheduler".into(),
                expected_effect: "not measured in VM".into(),
                risk: "disk".into(),
                reboot_required: false,
                service_restart: None,
                evidence: "available option".into(),
            },
        ];
        let id = apply_with_guard(root.path(), &recommendations, true, &NoopGuard).unwrap();
        assert_eq!(fs::read_to_string(swappiness).unwrap(), "10");
        assert_eq!(fs::read_to_string(governor).unwrap(), "performance");
        assert_eq!(fs::read_to_string(scheduler).unwrap(), "none");
        rollback_with_guard(root.path(), &id, &NoopGuard).unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/vm/swappiness")).unwrap(),
            "60\n"
        );
        assert_eq!(
            fs::read_to_string(
                root.path()
                    .join("sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
            )
            .unwrap(),
            "powersave\n"
        );
        assert_eq!(
            fs::read_to_string(root.path().join("sys/block/vda/queue/scheduler")).unwrap(),
            "mq-deadline"
        );
        assert!(
            !root
                .path()
                .join("etc/sysctl.d/91-tunewright-low-latency.conf")
                .exists()
        );
    }

    #[test]
    fn missing_ssh_confirmation_rolls_back_after_simulated_reboot() {
        if std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() != Ok("1") {
            return;
        }
        let (root, recommendation) = fixture();
        let guard = CountingGuard::default();
        let id = apply_with_guard(root.path(), &[recommendation], true, &guard).unwrap();
        let tx_dir = root.path().join("var/lib/hosttuner/transactions");
        let mut tx: Transaction =
            serde_json::from_slice(&fs::read(tx_dir.join(format!("{id}.json"))).unwrap()).unwrap();
        tx.deadline_unix = 10;
        save_transaction(&tx_dir, &tx).unwrap();
        // A new process after reboot observes the durable transaction and timer.
        assert!(rollback_guard_at(root.path(), &id, &guard, 11).unwrap());
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/net/core/somaxconn")).unwrap(),
            "128\n"
        );
        assert_eq!(guard.disarms.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn ssh_disconnect_leaves_independent_watchdog_armed() {
        if std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() != Ok("1") {
            return;
        }
        let (root, recommendation) = fixture();
        let guard = CountingGuard::default();
        let id = apply_with_guard(root.path(), &[recommendation], true, &guard).unwrap();
        // Simulate the SSH client disappearing: no confirm call is made, but the
        // systemd-owned timer remains armed and can invoke the guard command.
        assert_eq!(guard.arms.load(std::sync::atomic::Ordering::SeqCst), 1);
        let tx_dir = root.path().join("var/lib/hosttuner/transactions");
        let mut tx: Transaction =
            serde_json::from_slice(&fs::read(tx_dir.join(format!("{id}.json"))).unwrap()).unwrap();
        tx.deadline_unix = 10;
        save_transaction(&tx_dir, &tx).unwrap();
        assert!(rollback_guard_at(root.path(), &id, &guard, 11).unwrap());
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/net/core/somaxconn")).unwrap(),
            "128\n"
        );
    }

    #[test]
    fn confirm_disarms_watchdog_and_repeated_rollback_is_rejected() {
        if std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() != Ok("1") {
            return;
        }
        let (root, recommendation) = fixture();
        let guard = CountingGuard::default();
        let id = apply_with_guard(root.path(), &[recommendation], true, &guard).unwrap();
        assert_eq!(confirm(root.path(), &id, &guard).unwrap(), id);
        let tx_dir = root.path().join("var/lib/hosttuner/transactions");
        let mut tx: Transaction =
            serde_json::from_slice(&fs::read(tx_dir.join(format!("{id}.json"))).unwrap()).unwrap();
        tx.deadline_unix = 1;
        save_transaction(&tx_dir, &tx).unwrap();
        assert!(!rollback_guard_at(root.path(), &id, &guard, 2).unwrap());
        rollback_with_guard(root.path(), &id, &guard).unwrap();
        assert!(rollback_with_guard(root.path(), &id, &guard).is_err());
        assert_eq!(guard.disarms.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn one_setting_can_be_undone_and_the_rest_stays() {
        if !mutation_tests_enabled() {
            return;
        }
        let (root, net) = fixture();
        let swappiness = root.path().join("proc/sys/vm/swappiness");
        fs::create_dir_all(swappiness.parent().unwrap()).unwrap();
        fs::write(&swappiness, "60\n").unwrap();
        let swap = Recommendation {
            id: "low-latency.swappiness".into(),
            key: "vm.swappiness".into(),
            current: "60".into(),
            proposed: "10".into(),
            ..recommendation()
        };
        let somaxconn = root.path().join("proc/sys/net/core/somaxconn");
        let guard = CountingGuard::default();
        let id = apply_with_guard(root.path(), &[net, swap], true, &guard).unwrap();
        let undo = |only: &str| rollback_only(root.path(), &id, only, &guard);
        let refused = undo("vm.swappiness").unwrap_err().to_string();
        assert!(refused.contains("await confirmation"), "{refused}");
        confirm(root.path(), &id, &guard).unwrap();
        let unknown = undo("vm.dirty_ratio").unwrap_err().to_string();
        assert!(unknown.contains("vm.swappiness"), "{unknown}");

        assert_eq!(undo("vm.swappiness").unwrap().1, ["vm.swappiness"]);
        assert_eq!(fs::read_to_string(&swappiness).unwrap().trim(), "60");
        assert_eq!(fs::read_to_string(&somaxconn).unwrap().trim(), "4096");
        assert!(undo("vm.swappiness").is_err(), "it was already undone");

        // A later change of the undone setting is not touched by undoing the rest.
        fs::write(&swappiness, "30\n").unwrap();
        rollback_with_guard(root.path(), &id, &guard).unwrap();
        assert_eq!(fs::read_to_string(&somaxconn).unwrap().trim(), "128");
        assert_eq!(fs::read_to_string(&swappiness).unwrap().trim(), "30");
    }

    #[test]
    fn prepared_journal_recovers_partial_apply_after_process_crash() {
        if std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() != Ok("1") {
            return;
        }
        let (root, recommendation) = fixture();
        let id = "123-456";
        let tx = Transaction {
            id: id.into(),
            state: "prepared".into(),
            deadline_unix: 10,
            undone: Vec::new(),
            entries: vec![Entry {
                rule_id: recommendation.id.clone(),
                key: recommendation.key.clone(),
                old_runtime: "128\n".into(),
                old_config: None,
                old_config_mode: None,
                config_existed: false,
                installed: None,
                inode: None,
            }],
        };
        let tx_dir = root.path().join("var/lib/hosttuner/transactions");
        fs::create_dir_all(&tx_dir).unwrap();
        save_transaction(&tx_dir, &tx).unwrap(); // durable undo record precedes mutation
        let config = config_path(root.path(), &recommendation.id)
            .unwrap()
            .unwrap();
        atomic_write(&config, b"net.core.somaxconn = 4096\n").unwrap();
        fs::write(
            runtime_path(root.path(), &recommendation.key).unwrap(),
            "4096\n",
        )
        .unwrap();
        let guard = CountingGuard::default();
        assert!(rollback_guard_at(root.path(), id, &guard, 11).unwrap());
        assert_eq!(
            fs::read_to_string(runtime_path(root.path(), &recommendation.key).unwrap()).unwrap(),
            "128\n"
        );
        assert!(!config.exists());
    }

    #[test]
    fn interprocess_apply_is_serialized() {
        if !mutation_tests_enabled() {
            return;
        }
        let (root, _) = fixture();
        let children = (0..6)
            .map(|_| spawn_worker(root.path(), "apply", ""))
            .collect::<Vec<_>>();
        let outcomes = collect_workers(children, root.path());
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| outcome.starts_with("OK "))
                .count(),
            1,
            "{outcomes:?}"
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| outcome.contains("already applied"))
                .count(),
            5,
            "{outcomes:?}"
        );
        let guard = NoopGuard;
        rollback_with_guard(root.path(), "latest", &guard).unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/net/core/somaxconn")).unwrap(),
            "128\n"
        );
    }

    #[test]
    fn interprocess_confirm_and_timer_rollback_are_serialized() {
        if !mutation_tests_enabled() {
            return;
        }
        let (root, rec) = fixture();
        let guard = NoopGuard;
        let id = apply_with_guard(root.path(), &[rec], true, &guard).unwrap();
        set_deadline(root.path(), &id, 0);
        let children = vec![
            spawn_worker(root.path(), "confirm", &id),
            spawn_worker(root.path(), "auto", &id),
        ];
        let outcomes = collect_workers(children, root.path());
        assert!(
            outcomes.iter().any(|outcome| outcome == "AUTO_ROLLED_BACK"),
            "{outcomes:?}"
        );
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/net/core/somaxconn")).unwrap(),
            "128\n"
        );
        let tx: Transaction = serde_json::from_slice(
            &fs::read(
                root.path()
                    .join(format!("var/lib/hosttuner/transactions/{id}.json")),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(tx.state, "rolled_back");
    }

    #[test]
    fn interprocess_repeated_rollbacks_restore_once() {
        if !mutation_tests_enabled() {
            return;
        }
        let (root, rec) = fixture();
        let guard = NoopGuard;
        apply_with_guard(root.path(), &[rec], true, &guard).unwrap();
        let children = vec![
            spawn_worker(root.path(), "rollback", "latest"),
            spawn_worker(root.path(), "rollback", "latest"),
        ];
        let outcomes = collect_workers(children, root.path());
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| outcome.starts_with("OK "))
                .count(),
            1,
            "{outcomes:?}"
        );
        assert_eq!(
            fs::read_to_string(root.path().join("proc/sys/net/core/somaxconn")).unwrap(),
            "128\n"
        );
    }

    #[test]
    fn interprocess_worker() -> anyhow::Result<()> {
        let (Some(root), Some(mode)) = (
            std::env::var_os("TW_LOCK_TEST_ROOT"),
            std::env::var("TW_LOCK_TEST_MODE").ok(),
        ) else {
            return Ok(());
        };
        let root = PathBuf::from(root);
        let result = match mode.as_str() {
            "apply" => apply_with_guard(&root, &[recommendation()], true, &NoopGuard)
                .map(|id| format!("OK {id}")),
            "confirm" => {
                let id = std::env::var("TW_LOCK_TEST_TX").unwrap();
                confirm(&root, &id, &NoopGuard).map(|id| format!("CONFIRMED {id}"))
            }
            "auto" => {
                let id = std::env::var("TW_LOCK_TEST_TX").unwrap();
                rollback_guard(&root, &id, &NoopGuard).map(|did_rollback| {
                    if did_rollback {
                        "AUTO_ROLLED_BACK".into()
                    } else {
                        "AUTO_NOT_DUE".into()
                    }
                })
            }
            "rollback" => {
                let id = std::env::var("TW_LOCK_TEST_TX").unwrap();
                rollback_with_guard(&root, &id, &NoopGuard).map(|id| format!("OK {id}"))
            }
            _ => anyhow::bail!("unknown worker mode"),
        };
        let output = match result {
            Ok(value) => value,
            Err(error) => format!("ERR {error:#}"),
        };
        fs::write(
            root.join(format!("worker-{}.out", std::process::id())),
            output,
        )?;
        Ok(())
    }

    #[test]
    fn apply_rechecks_ownership_and_requires_separate_reboot_consent() {
        if !mutation_tests_enabled() {
            return;
        }
        let (root, mut r) = fixture();
        r.reboot_required = true;
        let plan = std::slice::from_ref(&r);
        assert!(apply_with_guard(root.path(), plan, true, &NoopGuard).is_err());
        let path = config_path(root.path(), &r.id).unwrap().unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "# administrator").unwrap();
        assert!(apply_confirmed(root.path(), plan, true, true, &NoopGuard).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "# administrator");
        assert_eq!(read_runtime(root.path(), &r.key).unwrap(), "128\n");
        fs::remove_file(&path).unwrap();
        let id = apply_confirmed(root.path(), plan, true, true, &NoopGuard).unwrap();
        fs::write(&path, "# edited afterwards").unwrap();
        assert!(rollback_with_guard(root.path(), &id, &NoopGuard).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "# edited afterwards");
        assert_eq!(read_runtime(root.path(), &r.key).unwrap(), "128\n");
    }

    #[test]
    fn late_conflict_undoes_first_step_without_overwriting_foreign_file() {
        if !mutation_tests_enabled() {
            return;
        }
        struct Collision(PathBuf);
        impl RollbackGuard for Collision {
            fn arm(&self, _: &str) -> anyhow::Result<()> {
                fs::create_dir_all(self.0.parent().unwrap())?;
                fs::write(&self.0, "foreign")?;
                Ok(())
            }
            fn disarm(&self, _: &str) -> anyhow::Result<()> {
                Ok(())
            }
        }
        let (root, net) = fixture();
        let swap = Recommendation {
            id: "low-latency.swappiness".into(),
            key: "vm.swappiness".into(),
            current: "60".into(),
            proposed: "10".into(),
            ..net.clone()
        };
        let swap_path = runtime_path(root.path(), &swap.key).unwrap();
        fs::create_dir_all(swap_path.parent().unwrap()).unwrap();
        fs::write(&swap_path, "60\n").unwrap();
        let guard = Collision(config_path(root.path(), &net.id).unwrap().unwrap());
        let err = apply_with_guard(root.path(), &[swap, net], true, &guard).unwrap_err();
        assert!(err.to_string().contains("restored"));
        assert_eq!(fs::read_to_string(&guard.0).unwrap(), "foreign");
        assert_eq!(fs::read_to_string(swap_path).unwrap(), "60\n");
        assert!(!root.path().join("etc/sysctl.d").join(SWAP_FILE).exists());
    }

    fn mutation_tests_enabled() -> bool {
        std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() == Ok("1")
    }

    fn set_deadline(root: &Path, id: &str, deadline: u64) {
        let path = root.join(format!("var/lib/hosttuner/transactions/{id}.json"));
        let mut tx: Transaction = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        tx.deadline_unix = deadline;
        save_transaction(path.parent().unwrap(), &tx).unwrap();
    }

    fn spawn_worker(root: &Path, mode: &str, id: &str) -> std::process::Child {
        std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("apply::tests::interprocess_worker")
            .env("TW_ALLOW_MUTATION_TESTS", "1")
            .env("TW_LOCK_TEST_ROOT", root)
            .env("TW_LOCK_TEST_MODE", mode)
            .env("TW_LOCK_TEST_TX", id)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    fn collect_workers(children: Vec<std::process::Child>, root: &Path) -> Vec<String> {
        children
            .into_iter()
            .map(|mut child| {
                let status = child.wait().unwrap();
                assert!(status.success(), "worker process failed: {status}");
                let path = root.join(format!("worker-{}.out", child.id()));
                fs::read_to_string(path).unwrap()
            })
            .collect()
    }

    struct NoopGuard;
    impl RollbackGuard for NoopGuard {
        fn arm(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
        fn disarm(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct CountingGuard {
        arms: std::sync::atomic::AtomicUsize,
        disarms: std::sync::atomic::AtomicUsize,
    }
    impl RollbackGuard for CountingGuard {
        fn arm(&self, _: &str) -> anyhow::Result<()> {
            self.arms.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        fn disarm(&self, _: &str) -> anyhow::Result<()> {
            self.disarms
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }
}
