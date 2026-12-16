//! Nightly archives of chosen folders, made by a small script and a systemd timer that need
//! nothing from Tunewright afterwards; a check that the newest archive really unpacks; and a
//! restore into a folder of its own, never over the originals. The archives stay on this server,
//! so they do not protect against losing its disk.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

pub const DIR: &str = "/var/backups/tunewright";
const SCRIPT: &str = "/usr/local/lib/tunewright/backup.sh";
const SERVICE: &str = "/etc/systemd/system/tunewright-backup.service";
const TIMER: &str = "/etc/systemd/system/tunewright-backup.timer";

#[derive(Debug, Clone, Serialize)]
pub struct Archive {
    pub name: String,
    pub bytes: u64,
    pub time: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    pub paths: Vec<String>,
    pub keep: u32,
    pub timer_active: bool,
    pub next: String,
    /// Newest first.
    pub archives: Vec<Archive>,
}

pub fn valid_path(path: &str) -> bool {
    let banned = ["/proc", "/sys", "/dev", "/run"];
    path.starts_with('/')
        && path.len() > 1
        && !path.contains("..")
        && path
            .chars()
            .all(|c| c.is_alphanumeric() || "/._- ".contains(c))
        && !banned.iter().any(|b| Path::new(path).starts_with(b))
        // An archive that holds the archives grows without end.
        && !Path::new(DIR).starts_with(path)
        && !Path::new(path).starts_with(DIR)
}

pub fn script(paths: &[String], keep: u32) -> String {
    let quoted: Vec<String> = paths.iter().map(|p| format!("'{p}'")).collect();
    format!(
        "#!/bin/sh\n# Written by Tunewright.\nset -eu\numask 077\nd={DIR}\nmkdir -p \"$d\"\n\
         f=\"$d/backup-$(date -u +%Y%m%d-%H%M%S).tar.gz\"\n\
         # 1 means a file changed while it was read: the archive is still whole.\n\
         tar -czf \"$f.part\" --one-file-system -- {} || [ $? -eq 1 ]\n\
         mv \"$f.part\" \"$f\"\n\
         (cd \"$d\" && sha256sum \"$(basename \"$f\")\" > \"$(basename \"$f\").sha256\")\n\
         ls -1 \"$d\"/backup-*.tar.gz | sort -r | tail -n +{} | while read -r old; do \
         rm -f \"$old\" \"$old.sha256\"; done\necho \"$f\"\n",
        quoted.join(" "),
        keep + 1
    )
}

fn must(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("could not start {program}"))?;
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn set_up(paths: &[String], keep: u32) -> Result<String> {
    ensure!(!paths.is_empty(), "Choose what to back up");
    ensure!((1..=60).contains(&keep), "Keep from 1 to 60 copies");
    for p in paths {
        ensure!(valid_path(p), "`{p}` cannot be backed up this way");
        ensure!(Path::new(p).exists(), "{p} is not there");
    }
    fs::create_dir_all("/usr/local/lib/tunewright")?;
    fs::create_dir_all(DIR)?;
    fs::set_permissions(DIR, fs::Permissions::from_mode(0o700))?;
    fs::write(SCRIPT, script(paths, keep))?;
    fs::set_permissions(SCRIPT, fs::Permissions::from_mode(0o700))?;
    fs::write(
        format!("{DIR}/config.json"),
        serde_json::json!({"paths": paths, "keep": keep}).to_string(),
    )?;
    fs::write(
        SERVICE,
        format!(
            "[Unit]\nDescription=Tunewright backup\n[Service]\nType=oneshot\nExecStart={SCRIPT}\n\
             Nice=15\nIOSchedulingClass=idle\n"
        ),
    )?;
    fs::write(
        TIMER,
        "[Unit]\nDescription=Tunewright backup every night\n[Timer]\nOnCalendar=*-*-* 03:30\n\
         RandomizedDelaySec=15m\nPersistent=true\n[Install]\nWantedBy=timers.target\n",
    )?;
    must("systemctl", &["daemon-reload"])?;
    must("systemctl", &["enable", "--now", "tunewright-backup.timer"])?;
    Ok(format!("Every night, {keep} copies are kept in {DIR}."))
}

/// Stops the nightly run; the archives already made stay.
pub fn remove() -> Result<String> {
    must(
        "systemctl",
        &["disable", "--now", "tunewright-backup.timer"],
    )?;
    for file in [SERVICE, TIMER, SCRIPT] {
        let _ = fs::remove_file(file);
    }
    must("systemctl", &["daemon-reload"])?;
    Ok(format!(
        "The nightly backup is off. The archives stay in {DIR}."
    ))
}

pub fn run() -> Result<String> {
    ensure!(Path::new(SCRIPT).is_file(), "Set the backup up first");
    Ok(must("nice", &["-n", "15", SCRIPT])?.trim().to_owned())
}

fn archives() -> Vec<Archive> {
    let mut list: Vec<Archive> = fs::read_dir(DIR)
        .map(|d| {
            d.filter_map(Result::ok)
                .filter_map(|e| {
                    let name = e.file_name().into_string().ok()?;
                    let meta = e.metadata().ok()?;
                    let time = meta.modified().ok()?;
                    (name.starts_with("backup-") && name.ends_with(".tar.gz")).then(|| Archive {
                        name,
                        bytes: meta.len(),
                        time: time
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    list.sort_by(|a, b| b.name.cmp(&a.name));
    list
}

pub fn status() -> Status {
    let config: serde_json::Value = fs::read(format!("{DIR}/config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let set_up = Path::new(SCRIPT).is_file();
    let ask = |args: &[&str]| {
        must("systemctl", args)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    Status {
        paths: config["paths"]
            .as_array()
            .filter(|_| set_up)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        keep: config["keep"].as_u64().unwrap_or(7) as u32,
        timer_active: ask(&["is-active", "tunewright-backup.timer"]) == "active",
        next: ask(&[
            "show",
            "tunewright-backup.timer",
            "--property=NextElapseUSecRealtime",
            "--value",
        ]),
        archives: archives(),
    }
}

fn newest(name: Option<&str>) -> Result<String> {
    let all = archives();
    let found = match name {
        Some(n) => all.iter().find(|a| a.name == n),
        None => all.first(),
    };
    Ok(found.context("There is no such backup")?.name.clone())
}

/// Unpacks an archive into a new folder under the backup folder and returns it.
fn unpack(name: &str, prefix: &str) -> Result<std::path::PathBuf> {
    must(
        "sh",
        &[
            "-c",
            "cd \"$1\" && sha256sum -c --status \"$2.sha256\"",
            "sh",
            DIR,
            name,
        ],
    )
    .context("the archive does not match its checksum: it is damaged")?;
    let stamp = name
        .trim_start_matches("backup-")
        .trim_end_matches(".tar.gz");
    let into = Path::new(DIR).join(format!("{prefix}-{stamp}"));
    ensure!(!into.exists(), "{} is already there", into.display());
    fs::create_dir(&into)?;
    fs::set_permissions(&into, fs::Permissions::from_mode(0o700))?;
    let archive = format!("{DIR}/{name}");
    let folder = into.to_string_lossy().into_owned();
    must(
        "nice",
        &["-n", "15", "tar", "-xzf", &archive, "-C", &folder],
    )
    .inspect_err(|_| drop(fs::remove_dir_all(&into)))?;
    Ok(into)
}

/// Unpacks the newest archive, counts what came out and removes it again.
pub fn verify() -> Result<String> {
    let name = newest(None)?;
    let into = unpack(&name, "verify")?;
    let folder = into.to_string_lossy().into_owned();
    let files = must("find", &[&folder, "-type", "f", "-printf", "."]);
    fs::remove_dir_all(&into)?;
    Ok(format!(
        "{name} unpacks: {} files, checksum matches.",
        files?.len()
    ))
}

pub fn restore(name: &str) -> Result<String> {
    let name = newest(Some(name))?;
    let into = unpack(&name, "restore")?;
    Ok(format!(
        "Unpacked into {}. Copy what you need from there; nothing was overwritten.",
        into.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_folders_outside_the_archives_are_taken() {
        for no in [
            "/",
            "/proc/1",
            "/var",
            "/var/backups",
            "/var/backups/tunewright/x",
            "etc",
            "/srv/a'; rm -rf /",
            "/srv/../etc",
            "/srv/$(x)",
        ] {
            assert!(!valid_path(no), "{no}");
        }
        assert!(valid_path("/etc") && valid_path("/srv/my site"));
        let text = script(&["/etc".into(), "/srv/my site".into()], 7);
        assert!(text.contains("-- '/etc' '/srv/my site'") && text.contains("tail -n +8"));
    }
}
