//! Persistent rollback guard for network changes; requires systemd on the target.
use std::{fs, io::Write, path::PathBuf, process::Command};

pub trait RollbackGuard {
    fn arm(&self, transaction_id: &str) -> anyhow::Result<()>;
    fn disarm(&self, transaction_id: &str) -> anyhow::Result<()>;
}

pub struct SystemdGuard;
/// Same persistent timer, but for security fixes: it runs `tw fix-guard ID`.
pub struct SystemdFixGuard;

impl RollbackGuard for SystemdGuard {
    fn arm(&self, id: &str) -> anyhow::Result<()> {
        arm_kind("rollback", id)
    }
    fn disarm(&self, id: &str) -> anyhow::Result<()> {
        disarm_kind("rollback", id)
    }
}
impl RollbackGuard for SystemdFixGuard {
    fn arm(&self, id: &str) -> anyhow::Result<()> {
        arm_kind("fix", id)
    }
    fn disarm(&self, id: &str) -> anyhow::Result<()> {
        disarm_kind("fix", id)
    }
}

fn subcommand(kind: &str) -> &'static str {
    if kind == "fix" {
        "fix-guard"
    } else {
        "rollback-guard"
    }
}

fn systemctl(args: &[&str]) -> anyhow::Result<std::process::Output> {
    Ok(Command::new("/usr/bin/systemctl").args(args).output()?)
}

fn arm_kind(kind: &str, id: &str) -> anyhow::Result<()> {
    validate_id(id)?;
    // The timer may fire after `tw` is gone: it can be a temporary copy that a remote client
    // removes. Keep our own copy until the timer is disarmed.
    let executable = keep_copy(
        &std::env::current_exe()?,
        std::path::Path::new(GUARD_DIR),
        &format!("{kind}-{id}"),
    )?;
    let dir = PathBuf::from("/etc/systemd/system");
    let service = dir.join(format!("tunewright-{kind}-{id}.service"));
    let timer = dir.join(format!("tunewright-{kind}-{id}.timer"));
    let command = quote_systemd_arg(&executable.to_string_lossy())?;
    atomic_unit(&service, unit_service(kind, id, &command).as_bytes())?;
    if let Err(error) = atomic_unit(&timer, unit_timer(kind, id).as_bytes()) {
        cleanup_units(kind, id);
        return Err(error);
    }
    let reload = systemctl(&["daemon-reload"])?;
    if !reload.status.success() {
        cleanup_units(kind, id);
        let _ = systemctl(&["daemon-reload"]);
        anyhow::bail!(
            "systemd daemon-reload failed: {}",
            String::from_utf8_lossy(&reload.stderr).trim()
        );
    }
    let enable = systemctl(&["enable", "--now", &format!("tunewright-{kind}-{id}.timer")])?;
    if !enable.status.success() {
        cleanup_units(kind, id);
        let _ = systemctl(&["daemon-reload"]);
        anyhow::bail!(
            "Could not enable the persistent timer; the change was cancelled: {}",
            String::from_utf8_lossy(&enable.stderr).trim()
        );
    }
    Ok(())
}

const GUARD_DIR: &str = "/usr/local/lib/tunewright/guard";

fn keep_copy(
    source: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
) -> anyhow::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(dir)?;
    let target = dir.join(name);
    let copy = fs::copy(source, &target)
        .and_then(|_| fs::set_permissions(&target, fs::Permissions::from_mode(0o700)))
        .and_then(|()| fs::File::open(&target)?.sync_all());
    if let Err(error) = copy {
        let _ = fs::remove_file(&target);
        return Err(anyhow::anyhow!(
            "Could not keep a copy of tw for the automatic undo; the change was cancelled: {error}"
        ));
    }
    Ok(target)
}

fn disarm_kind(kind: &str, id: &str) -> anyhow::Result<()> {
    validate_id(id)?;
    let output = systemctl(&["disable", "--now", &format!("tunewright-{kind}-{id}.timer")])?;
    anyhow::ensure!(
        output.status.success(),
        "Could not stop the auto-rollback timer: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    cleanup_units(kind, id);
    let reload = systemctl(&["daemon-reload"])?;
    anyhow::ensure!(
        reload.status.success(),
        "Could not refresh systemd after removing the timer"
    );
    Ok(())
}

fn unit_timer(kind: &str, id: &str) -> String {
    format!(
        "[Unit]\nDescription=Tunewright persistent rollback watchdog {id}\n[Timer]\nOnCalendar=*-*-* *:*:0/5\nPersistent=true\nAccuracySec=1s\nUnit=tunewright-{kind}-{id}.service\n[Install]\nWantedBy=timers.target\n"
    )
}

fn unit_service(kind: &str, id: &str, executable: &str) -> String {
    format!(
        "[Unit]\nDescription=Tunewright rollback guard {id}\n[Service]\nType=oneshot\nExecStart={executable} {} {id}\n",
        subcommand(kind)
    )
}

fn quote_systemd_arg(arg: &str) -> anyhow::Result<String> {
    anyhow::ensure!(!arg.contains(['\n', '\r']), "Invalid binary path");
    Ok(format!(
        "\"{}\"",
        arg.replace('%', "%%")
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    ))
}

fn atomic_unit(path: &std::path::Path, content: &[u8]) -> anyhow::Result<()> {
    let temp = path.with_extension(format!("unit.tmp-{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    file.write_all(content)?;
    file.sync_all()?;
    fs::hard_link(&temp, path)?;
    fs::remove_file(temp)?;
    fs::File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}

fn cleanup_units(kind: &str, id: &str) {
    let dir = PathBuf::from("/etc/systemd/system");
    let _ = fs::remove_file(dir.join(format!("tunewright-{kind}-{id}.service")));
    let _ = fs::remove_file(dir.join(format!("tunewright-{kind}-{id}.timer")));
    let _ = fs::remove_file(PathBuf::from(GUARD_DIR).join(format!("{kind}-{id}")));
}

pub fn validate_id(id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-'),
        "Invalid transaction ID"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_survives_reboot_and_checks_deadline_frequently() {
        let timer = unit_timer("rollback", "123-456");
        assert!(timer.contains("Persistent=true"));
        assert!(timer.contains("OnCalendar=*-*-* *:*:0/5"));
        assert!(timer.contains("Unit=tunewright-rollback-123-456.service"));
        let check = Command::new("/usr/bin/systemd-analyze")
            .args(["calendar", "*-*-* *:*:0/5"])
            .output();
        if let Ok(output) = check {
            assert!(
                output.status.success(),
                "systemd rejected persistent timer calendar"
            );
        }
    }
    #[test]
    fn fix_guard_runs_its_own_subcommand_and_unit_names() {
        let service = unit_service("fix", "7-8", "\"/usr/local/bin/tw\"");
        assert!(service.contains("\"/usr/local/bin/tw\" fix-guard 7-8"));
        assert!(unit_timer("fix", "7-8").contains("Unit=tunewright-fix-7-8.service"));
        assert!(unit_service("rollback", "7-8", "x").contains("rollback-guard 7-8"));
    }
    #[test]
    fn the_timer_keeps_its_own_copy_of_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("temporary-tw");
        fs::write(&source, b"program").unwrap();
        let kept = keep_copy(&source, &dir.path().join("guard"), "fix-1-2").unwrap();
        fs::remove_file(&source).unwrap();
        assert_eq!(fs::read(kept).unwrap(), b"program");
        assert!(keep_copy(&source, dir.path(), "fix-3-4").is_err());
    }
    #[test]
    fn systemd_arguments_are_quoted_and_specifiers_escaped() {
        assert_eq!(
            quote_systemd_arg("/opt/Tune % tools/tw").unwrap(),
            "\"/opt/Tune %% tools/tw\""
        );
        assert!(quote_systemd_arg("/bin/tw\nExecStart=/evil").is_err());
    }
    #[test]
    fn generated_service_and_timer_pass_systemd_unit_validation() {
        let Ok(systemd_analyze) = std::fs::metadata("/usr/bin/systemd-analyze") else {
            return;
        };
        assert!(systemd_analyze.is_file());
        let dir = tempfile::tempdir().unwrap();
        let service = dir.path().join("tunewright-rollback-1-2.service");
        let timer = dir.path().join("tunewright-rollback-1-2.timer");
        fs::write(
            &service,
            unit_service("rollback", "1-2", "\"/usr/bin/true\""),
        )
        .unwrap();
        fs::write(&timer, unit_timer("rollback", "1-2")).unwrap();
        let output = Command::new("/usr/bin/systemd-analyze")
            .arg("verify")
            .arg(&service)
            .arg(&timer)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
