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

struct OperationLock(fs::File);
impl OperationLock {
    fn acquire(root: &Path) -> anyhow::Result<Self> {
        let directory = root.join("var/lib/tunewright");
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
                let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
                anyhow::ensure!(
                    result == 0,
                    "Не удалось получить блокировку Tunewright: {}",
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
            unsafe {
                libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Serialize, Deserialize)]
struct Transaction {
    id: String,
    state: String,
    deadline_unix: u64,
    entries: Vec<Entry>,
}
#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    rule_id: String,
    key: String,
    old_runtime: String,
    old_config: Option<Vec<u8>>,
    old_config_mode: Option<u32>,
    config_existed: bool,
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
    anyhow::ensure!(confirmed, "Изменения требуют явного подтверждения");
    anyhow::ensure!(!recommendations.is_empty(), "В плане нет изменений");
    let _lock = OperationLock::acquire(root)?;
    crate::bench::load_baseline(root)
        .map_err(|_| anyhow::anyhow!("Сначала выполните `sudo tw bench` для базового замера"))?;
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let id = format!(
        "{epoch}-{}-{:010}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    );
    let tx_dir = root.join("var/lib/tunewright/transactions");
    fs::create_dir_all(&tx_dir)?;
    let mut tx = Transaction {
        id: id.clone(),
        state: "prepared".into(),
        deadline_unix: epoch + 120,
        entries: Vec::new(),
    };

    for item in recommendations {
        let action = action_for(&item.key, &item.proposed)?;
        validate_action(&action)?;
        let config = config_path(root, &item.id)?;
        let old_runtime = read_runtime(root, &item.key)?;
        let old_config = match config.as_ref().map(fs::read).transpose() {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let old_config_mode = if old_config.is_some() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                Some(fs::metadata(config.as_ref().unwrap())?.permissions().mode())
            }
            #[cfg(not(unix))]
            {
                None
            }
        } else {
            None
        };
        tx.entries.push(Entry {
            rule_id: item.id.clone(),
            key: item.key.clone(),
            old_runtime,
            config_existed: old_config.is_some(),
            old_config,
            old_config_mode,
        });
    }
    let pending: Vec<_> = recommendations
        .iter()
        .filter(|item| {
            let config = config_path(root, &item.id);
            let desired = format!("{} = {}\n", item.key, item.proposed);
            read_runtime(root, &item.key)
                .map(|value| value.trim() != item.proposed)
                .unwrap_or(true)
                || match config {
                    Ok(Some(path)) => fs::read_to_string(path)
                        .map(|value| value != desired)
                        .unwrap_or(true),
                    Ok(None) => false,
                    Err(_) => true,
                }
        })
        .collect();
    if pending.is_empty() {
        anyhow::bail!("Настройки уже применены; изменений не требуется");
    }
    tx.entries
        .retain(|entry| pending.iter().any(|item| item.id == entry.rule_id));
    save_transaction(&tx_dir, &tx)?;
    let needs_guard = pending.iter().any(|item| item.key.starts_with("net."));
    if needs_guard {
        guard.arm(&id)?;
    }

    let result = (|| {
        for item in &pending {
            if let Some(config) = config_path(root, &item.id)? {
                atomic_write(
                    &config,
                    format!("{} = {}\n", item.key, item.proposed).as_bytes(),
                )?;
            }
            write_runtime(root, &item.key, &item.proposed)?;
        }
        tx.state = "applied".into();
        save_transaction(&tx_dir, &tx)
    })();
    if let Err(error) = result {
        let rollback_result = restore(root, &tx);
        if needs_guard {
            let _ = guard.disarm(&id);
        }
        tx.state = if rollback_result.is_ok() {
            "rolled_back_after_error"
        } else {
            "rollback_failed"
        }
        .into();
        let _ = save_transaction(&tx_dir, &tx);
        return Err(error.context(
            "применение не завершилось; выполнена попытка восстановить исходное состояние",
        ));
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

fn rollback_unlocked(
    root: &Path,
    requested: &str,
    guard: &dyn RollbackGuard,
) -> anyhow::Result<String> {
    let dir = root.join("var/lib/tunewright/transactions");
    let id = if requested == "latest" {
        latest_id(&dir)?
    } else {
        requested.to_owned()
    };
    anyhow::ensure!(safe_id(&id), "Недопустимый идентификатор транзакции");
    let path = dir.join(format!("{id}.json"));
    let bytes = fs::read(&path)
        .with_context(|| format!("не удалось прочитать журнал транзакции {}", path.display()))?;
    let mut tx: Transaction = serde_json::from_slice(&bytes)
        .with_context(|| format!("не удалось разобрать журнал транзакции {}", path.display()))?;
    anyhow::ensure!(
        tx.state == "applied" || tx.state == "prepared" || tx.state == "confirmed",
        "Транзакция не находится в состоянии, допускающем откат"
    );
    if tx.entries.iter().any(|entry| entry.key.starts_with("net.")) {
        let _ = guard.disarm(&id);
    }
    restore(root, &tx)?;
    tx.state = "rolled_back".into();
    save_transaction(&dir, &tx)?;
    Ok(id)
}

pub fn confirm(root: &Path, requested: &str, guard: &dyn RollbackGuard) -> anyhow::Result<String> {
    let _lock = OperationLock::acquire(root)?;
    anyhow::ensure!(
        requested != "latest",
        "Для подтверждения нужен ID транзакции"
    );
    anyhow::ensure!(safe_id(requested), "Недопустимый идентификатор транзакции");
    let path = root.join(format!("var/lib/tunewright/transactions/{requested}.json"));
    let mut tx: Transaction = serde_json::from_slice(&fs::read(&path)?)?;
    anyhow::ensure!(
        tx.id == requested && (tx.state == "applied" || tx.state == "confirmed"),
        "Транзакция уже отменена или не найдена"
    );
    anyhow::ensure!(
        tx.entries.iter().any(|entry| entry.key.starts_with("net.")),
        "Для этой транзакции сетевое подтверждение не требуется"
    );
    if tx.state == "applied" {
        anyhow::ensure!(
            now_unix() < tx.deadline_unix,
            "Срок подтверждения истёк; дождитесь автоматического отката"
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
    anyhow::ensure!(safe_id(requested), "Недопустимый идентификатор транзакции");
    let path = root.join(format!("var/lib/tunewright/transactions/{requested}.json"));
    let tx: Transaction = serde_json::from_slice(&fs::read(path)?)?;
    anyhow::ensure!(
        tx.id == requested,
        "Идентификатор транзакции не совпадает с журналом"
    );
    if now < tx.deadline_unix {
        return Ok(false);
    }
    if tx.state != "applied" && tx.state != "prepared" {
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
        anyhow::bail!("Не удалось полностью восстановить: {}", errors.join("; "))
    }
}

fn runtime_path(root: &Path, key: &str) -> anyhow::Result<PathBuf> {
    let path = if let Some(sysctl) = key.strip_prefix("sysctl:") {
        sysctl_path(root, sysctl)?
    } else if let Some(cpu) = key.strip_prefix("cpu:") {
        anyhow::ensure!(
            cpu.strip_prefix("cpu")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "Недопустимый CPU"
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
            "Недопустимое устройство"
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
            .ok_or_else(|| anyhow::anyhow!("Активный I/O scheduler не найден"))?;
        Ok(active.to_owned())
    } else {
        Ok(value)
    }
}
fn sysctl_path(root: &Path, key: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        matches!(key, "net.core.somaxconn" | "vm.swappiness"),
        "Недопустимый sysctl"
    );
    Ok(root.join(format!("proc/sys/{}", key.replace('.', "/"))))
}
fn write_runtime(root: &Path, key: &str, value: &str) -> anyhow::Result<()> {
    let path = runtime_path(root, key)?;
    if root == Path::new("/") {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .with_context(|| format!("не удалось открыть runtime-настройку {}", path.display()))?;
        file.write_all(value.as_bytes())
            .with_context(|| format!("не удалось записать runtime-настройку {}", path.display()))?;
        file.flush()
            .with_context(|| format!("не удалось сбросить runtime-настройку {}", path.display()))?;
    } else {
        // A regular file under an injected test/chroot root emulates a proc sysctl.
        fs::write(&path, value)
            .with_context(|| format!("не удалось записать runtime-настройку {}", path.display()))?;
    }
    Ok(())
}
fn config_path(root: &Path, rule_id: &str) -> anyhow::Result<Option<PathBuf>> {
    let file = match rule_id {
        "web.listen-backlog" => "90-tunewright-web-listen-backlog.conf",
        "low-latency.swappiness" => "91-tunewright-low-latency.conf",
        _ if rule_id.starts_with("low-latency.cpu-governor.cpu")
            || rule_id.starts_with("low-latency.io-scheduler.") =>
        {
            return Ok(None);
        }
        _ => anyhow::bail!("Недопустимый идентификатор правила"),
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
            (tx.state == "applied" || tx.state == "prepared" || tx.state == "confirmed")
                .then_some(tx.id)
        })
        .collect();
    items.sort();
    items
        .pop()
        .ok_or_else(|| anyhow::anyhow!("Транзакции не найдены"))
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
        .ok_or_else(|| anyhow::anyhow!("У файла нет родительского каталога"))?;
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
                    .join(format!("var/lib/tunewright/transactions/{id}.json"))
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
        let tx_dir = root.path().join("var/lib/tunewright/transactions");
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
        let tx_dir = root.path().join("var/lib/tunewright/transactions");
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
        let tx_dir = root.path().join("var/lib/tunewright/transactions");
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
            entries: vec![Entry {
                rule_id: recommendation.id.clone(),
                key: recommendation.key.clone(),
                old_runtime: "128\n".into(),
                old_config: None,
                old_config_mode: None,
                config_existed: false,
            }],
        };
        let tx_dir = root.path().join("var/lib/tunewright/transactions");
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
                .filter(|outcome| outcome.contains("уже применены"))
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
                    .join(format!("var/lib/tunewright/transactions/{id}.json")),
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

    fn mutation_tests_enabled() -> bool {
        std::env::var("TW_ALLOW_MUTATION_TESTS").as_deref() == Ok("1")
    }

    fn set_deadline(root: &Path, id: &str, deadline: u64) {
        let path = root.join(format!("var/lib/tunewright/transactions/{id}.json"));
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
