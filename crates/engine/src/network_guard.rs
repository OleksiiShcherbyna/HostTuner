//! Persistent rollback guard for network changes; requires systemd on the target.
use std::{fs, io::Write, path::PathBuf, process::Command};

pub trait RollbackGuard {
    fn arm(&self, transaction_id: &str) -> anyhow::Result<()>;
    fn disarm(&self, transaction_id: &str) -> anyhow::Result<()>;
}

pub struct SystemdGuard;
impl RollbackGuard for SystemdGuard {
    fn arm(&self, id: &str) -> anyhow::Result<()> {
        validate_id(id)?;
        let executable = std::env::current_exe()?;
        let dir = PathBuf::from("/etc/systemd/system");
        let service = dir.join(format!("tunewright-rollback-{id}.service"));
        let timer = dir.join(format!("tunewright-rollback-{id}.timer"));
        let command = quote_systemd_arg(&executable.to_string_lossy())?;
        atomic_unit(&service, service_contents(id, &command).as_bytes())?;
        if let Err(error) = atomic_unit(&timer, timer_contents(id).as_bytes()) {
            cleanup_units(id);
            return Err(error);
        }
        let reload = Command::new("/usr/bin/systemctl")
            .arg("daemon-reload")
            .output()?;
        if !reload.status.success() {
            cleanup_units(id);
            let _ = Command::new("/usr/bin/systemctl")
                .arg("daemon-reload")
                .output();
            anyhow::bail!(
                "systemd daemon-reload не удался: {}",
                String::from_utf8_lossy(&reload.stderr).trim()
            );
        }
        let enable = Command::new("/usr/bin/systemctl")
            .arg("enable")
            .arg("--now")
            .arg(format!("tunewright-rollback-{id}.timer"))
            .output()?;
        if !enable.status.success() {
            cleanup_units(id);
            let _ = Command::new("/usr/bin/systemctl")
                .arg("daemon-reload")
                .output();
            anyhow::bail!(
                "Не удалось включить постоянный таймер; сетевое изменение отменено: {}",
                String::from_utf8_lossy(&enable.stderr).trim()
            );
        }
        Ok(())
    }

    fn disarm(&self, id: &str) -> anyhow::Result<()> {
        validate_id(id)?;
        let unit = format!("tunewright-rollback-{id}.timer");
        let output = Command::new("/usr/bin/systemctl")
            .arg("disable")
            .arg("--now")
            .arg(unit)
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "Не удалось остановить таймер автоотката: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        cleanup_units(id);
        let reload = Command::new("/usr/bin/systemctl")
            .arg("daemon-reload")
            .output()?;
        anyhow::ensure!(
            reload.status.success(),
            "Не удалось обновить systemd после удаления таймера"
        );
        Ok(())
    }
}

fn timer_contents(id: &str) -> String {
    format!(
        "[Unit]\nDescription=Tunewright persistent rollback watchdog {id}\n[Timer]\nOnCalendar=*-*-* *:*:0/5\nPersistent=true\nAccuracySec=1s\nUnit=tunewright-rollback-{id}.service\n[Install]\nWantedBy=timers.target\n"
    )
}

fn service_contents(id: &str, executable: &str) -> String {
    format!(
        "[Unit]\nDescription=Tunewright rollback guard {id}\n[Service]\nType=oneshot\nExecStart={executable} rollback-guard {id}\n"
    )
}

fn quote_systemd_arg(arg: &str) -> anyhow::Result<String> {
    anyhow::ensure!(!arg.contains(['\n', '\r']), "Недопустимый путь к бинарнику");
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

fn cleanup_units(id: &str) {
    let dir = PathBuf::from("/etc/systemd/system");
    let _ = fs::remove_file(dir.join(format!("tunewright-rollback-{id}.service")));
    let _ = fs::remove_file(dir.join(format!("tunewright-rollback-{id}.timer")));
}

pub fn validate_id(id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-'),
        "Недопустимый идентификатор транзакции"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_survives_reboot_and_checks_deadline_frequently() {
        let timer = timer_contents("123-456");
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
        fs::write(&service, service_contents("1-2", "\"/usr/bin/true\"")).unwrap();
        fs::write(&timer, timer_contents("1-2")).unwrap();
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
