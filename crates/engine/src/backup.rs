//! Nightly archives of chosen folders, made by a small script and a systemd timer that need
//! nothing from HostTuner afterwards; a check that the newest archive really unpacks; and a
//! restore into a folder of its own, never over the originals. A copy of each archive can also
//! be sent to another server over SSH or to an S3 bucket, and the databases dumped into it.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

pub const DIR: &str = "/var/backups/hosttuner";
const SCRIPT: &str = "/usr/local/lib/hosttuner/backup.sh";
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
    /// Where a copy of each archive is sent; empty when they only stay here.
    pub to: String,
    pub databases: bool,
    /// The last archive that arrived there.
    pub sent: String,
    /// To be added on the receiving server.
    pub public_key: String,
    pub paths: Vec<String>,
    pub keep: u32,
    pub timer_active: bool,
    pub next: String,
    /// Newest first.
    pub archives: Vec<Archive>,
    /// Where the archives are kept on this server.
    pub dir: String,
    /// Folders made by "unpack": they stay until they are deleted.
    pub unpacked: Vec<Archive>,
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

const KEY: &str = "/etc/hosttuner/backup_key";
const S3_CONF: &str = "/etc/hosttuner/backup-s3.conf";

/// A place for the copies that are kept off this server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// `ssh://user@host[:port]/folder`
    Ssh {
        login: String,
        port: u16,
        dir: String,
    },
    /// `s3://endpoint/bucket/folder?region=name`
    S3 { url: String, region: String },
}

fn plain(text: &str, more: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && !text.contains("..")
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c) || more.contains(c))
}

/// Reads a destination. Only characters that mean nothing to a shell are let through.
pub fn destination(text: &str) -> Result<Destination> {
    let wrong = "Write the destination as ssh://user@host/folder or s3://endpoint/bucket/folder";
    if let Some(rest) = text.strip_prefix("ssh://") {
        let (login, path) = rest.split_once('/').context(wrong)?;
        let (user, host) = login.split_once('@').context(wrong)?;
        let (host, port) = match host.split_once(':') {
            Some((host, port)) => (host, port.parse().ok().context(wrong)?),
            None => (host, 22),
        };
        let dir = format!("/{}", path.trim_end_matches('/'));
        ensure!(
            plain(user, "") && plain(host, "") && dir.len() > 1 && plain(&dir, "/"),
            "{wrong}"
        );
        Ok(Destination::Ssh {
            login: format!("{user}@{host}"),
            port,
            dir,
        })
    } else if let Some(rest) = text.strip_prefix("s3://") {
        let (path, region) = rest.split_once("?region=").unwrap_or((rest, "us-east-1"));
        let path = path.trim_end_matches('/');
        ensure!(
            path.contains('/') && plain(path, "/:") && plain(region, ""),
            "{wrong}"
        );
        Ok(Destination::S3 {
            url: format!("https://{path}"),
            region: region.to_owned(),
        })
    } else {
        anyhow::bail!("{wrong}")
    }
}

/// Every database that can be found is written out as SQL: in containers and on the server.
/// A dump that fails does not stop the archive, but the run ends as failed.
const DUMPS: &str = r#"rm -rf "$d/dumps"
mkdir -p "$d/dumps"
dump() {
  out="$d/dumps/$1.sql"; shift
  if "$@" > "$out" 2>"$out.err"; then rm -f "$out.err"
  else echo "Could not dump $out: $(head -c 300 "$out.err")" >&2; rm -f "$out" "$out.err"; failed=1; fi
}
if command -v docker >/dev/null 2>&1; then
  for c in $(docker ps --format '{{.Names}}'); do
    case "$(docker inspect -f '{{.Config.Image}}' "$c")" in
      *postgres*|*postgis*|*pgvector*|*timescale*)
        docker exec "$c" sh -c 'command -v pg_dumpall' >/dev/null 2>&1 || continue
        dump "$c" docker exec "$c" sh -c 'exec pg_dumpall -U "${POSTGRES_USER:-postgres}"' ;;
      *mysql*|*mariadb*|*percona*)
        docker exec "$c" sh -c 'command -v mysqldump || command -v mariadb-dump' >/dev/null 2>&1 || continue
        dump "$c" docker exec "$c" sh -c 't=mysqldump; command -v mariadb-dump >/dev/null && t=mariadb-dump; MYSQL_PWD="${MARIADB_ROOT_PASSWORD:-$MYSQL_ROOT_PASSWORD}" exec "$t" --all-databases --single-transaction -uroot' ;;
    esac
  done
fi
if command -v pg_dumpall >/dev/null 2>&1 && systemctl is-active -q postgresql; then
  dump host-postgresql su postgres -c pg_dumpall
fi
if command -v mysqldump >/dev/null 2>&1 && { systemctl is-active -q mysql || systemctl is-active -q mariadb; }; then
  dump host-mysql mysqldump --all-databases --single-transaction
fi
"#;

fn upload(to: &Destination, keep: u32) -> String {
    let send = match to {
        Destination::Ssh { login, port, dir } => format!(
            "o='-i {KEY} -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o ConnectTimeout=20'\n\
             ssh $o -p {port} -- {login} \"mkdir -p '{dir}'\" || true\n\
             scp -q $o -P {port} -- \"$f\" \"$f.sha256\" '{login}:{dir}/'\n\
             ssh $o -p {port} -- {login} \"cd '{dir}' && ls -1 backup-*.tar.gz | sort -r | \
             tail -n +{} | while read -r x; do rm -f \\\"\\$x\\\" \\\"\\$x.sha256\\\"; done\" || true\n",
            keep + 1
        ),
        // Old copies in a bucket are removed by its own lifecycle rules.
        Destination::S3 { url, region } => format!(
            "for x in \"$f\" \"$f.sha256\"; do\n  curl -fsS --retry 3 -K {S3_CONF} \
             --aws-sigv4 'aws:amz:{region}:s3' -H 'x-amz-content-sha256: UNSIGNED-PAYLOAD' \
             -T \"$x\" '{url}/'\"$(basename \"$x\")\"\ndone\n"
        ),
    };
    format!("{send}basename \"$f\" > \"$d/sent\"\n")
}

pub fn script(paths: &[String], keep: u32, databases: bool, to: Option<&Destination>) -> String {
    let quoted: Vec<String> = paths.iter().map(|p| format!("'{p}'")).collect();
    let (dumps, extra) = if databases {
        (DUMPS, " -C \"$d\" dumps")
    } else {
        ("", "")
    };
    format!(
        "#!/bin/sh\n# Written by HostTuner.\nset -eu\numask 077\nd={DIR}\nmkdir -p \"$d\"\n\
         failed=0\n{dumps}\
         f=\"$d/backup-$(date -u +%Y%m%d-%H%M%S).tar.gz\"\n\
         # 1 means a file changed while it was read: the archive is still whole.\n\
         tar -czf \"$f.part\" --one-file-system {}{extra} || [ $? -eq 1 ]\n\
         mv \"$f.part\" \"$f\"\nrm -rf \"$d/dumps\"\n\
         (cd \"$d\" && sha256sum \"$(basename \"$f\")\" > \"$(basename \"$f\").sha256\")\n\
         ls -1 \"$d\"/backup-*.tar.gz | sort -r | tail -n +{} | while read -r old; do \
         rm -f \"$old\" \"$old.sha256\"; done\n{}echo \"$f\"\nexit $failed\n",
        quoted.join(" "),
        keep + 1,
        to.map(|to| upload(to, keep)).unwrap_or_default()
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

/// `secret` is `access-key:secret-key` for S3; an empty one keeps what was saved before.
pub fn set_up(
    paths: &[String],
    keep: u32,
    databases: bool,
    to: &str,
    secret: &str,
) -> Result<String> {
    ensure!(!paths.is_empty(), "Choose what to back up");
    ensure!((1..=60).contains(&keep), "Keep from 1 to 60 copies");
    for p in paths {
        ensure!(valid_path(p), "`{p}` cannot be backed up this way");
        ensure!(Path::new(p).exists(), "{p} is not there");
    }
    fs::create_dir_all("/usr/local/lib/hosttuner")?;
    fs::create_dir_all(DIR)?;
    fs::set_permissions(DIR, fs::Permissions::from_mode(0o700))?;
    let target = (!to.is_empty()).then(|| destination(to)).transpose()?;
    if let Some(target) = &target {
        fs::create_dir_all("/etc/hosttuner")?;
        match target {
            Destination::Ssh { .. } => {
                if !Path::new(KEY).is_file() {
                    let args = [
                        "-q",
                        "-t",
                        "ed25519",
                        "-N",
                        "",
                        "-C",
                        "tunewright-backup",
                        "-f",
                        KEY,
                    ];
                    must("ssh-keygen", &args)?;
                }
            }
            Destination::S3 { .. } => {
                let secret = secret.trim();
                if !secret.is_empty() {
                    ensure!(
                        secret.contains(':')
                            && !secret
                                .chars()
                                .any(|c| c.is_control() || "\"\\ ".contains(c)),
                        "Write the S3 keys as access-key:secret-key"
                    );
                    fs::write(S3_CONF, format!("user = \"{secret}\"\n"))?;
                    fs::set_permissions(S3_CONF, fs::Permissions::from_mode(0o600))?;
                }
                ensure!(Path::new(S3_CONF).is_file(), "Give the S3 keys");
            }
        }
    }
    fs::write(SCRIPT, script(paths, keep, databases, target.as_ref()))?;
    fs::set_permissions(SCRIPT, fs::Permissions::from_mode(0o700))?;
    fs::write(
        format!("{DIR}/config.json"),
        serde_json::json!({"paths": paths, "keep": keep, "databases": databases, "to": to})
            .to_string(),
    )?;
    fs::write(
        SERVICE,
        format!(
            "[Unit]\nDescription=HostTuner backup\n[Service]\nType=oneshot\nExecStart={SCRIPT}\n\
             Nice=15\nIOSchedulingClass=idle\n"
        ),
    )?;
    fs::write(
        TIMER,
        "[Unit]\nDescription=HostTuner backup every night\n[Timer]\nOnCalendar=*-*-* 03:30\n\
         RandomizedDelaySec=15m\nPersistent=true\n[Install]\nWantedBy=timers.target\n",
    )?;
    must("systemctl", &["daemon-reload"])?;
    must("systemctl", &["enable", "--now", "tunewright-backup.timer"])?;
    let mut done = format!("Every night, {keep} copies are kept in {DIR}.");
    if let Ok(public) = fs::read_to_string(format!("{KEY}.pub"))
        && to.starts_with("ssh://")
    {
        done.push_str("\nAdd this line to ~/.ssh/authorized_keys on the receiving server:\n");
        done.push_str(public.trim());
    }
    Ok(done)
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
    let to = config["to"].as_str().filter(|_| set_up).unwrap_or_default();
    let read = |path: String| {
        fs::read_to_string(path)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    Status {
        to: to.to_owned(),
        databases: set_up && config["databases"] == true,
        sent: read(format!("{DIR}/sent")),
        public_key: if to.starts_with("ssh://") {
            read(format!("{KEY}.pub"))
        } else {
            String::new()
        },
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
        dir: DIR.to_owned(),
        unpacked: unpacked(),
    }
}

/// The folders `restore` made, with their size and time, newest first.
fn unpacked() -> Vec<Archive> {
    let mut found: Vec<Archive> = fs::read_dir(DIR)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let meta = fs::symlink_metadata(e.path()).ok()?;
            if !name.starts_with("restore-") || !meta.is_dir() {
                return None;
            }
            let bytes = must("du", &["-sb", &e.path().to_string_lossy()])
                .ok()
                .and_then(|t| t.split_whitespace().next().and_then(|n| n.parse().ok()))
                .unwrap_or(0);
            let time = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            Some(Archive { name, bytes, time })
        })
        .collect();
    found.sort_by_key(|a| std::cmp::Reverse(a.time));
    found
}

/// Deletes an archive with its checksum, or a folder that "unpack" made. Nothing else in the
/// backup folder can be named here.
pub fn delete(name: &str) -> Result<String> {
    ensure!(
        !name.is_empty()
            && name.len() < 80
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c)),
        "That is not the name of a backup"
    );
    let path = Path::new(DIR).join(name);
    let meta = fs::symlink_metadata(&path).context("There is no such backup")?;
    if name.starts_with("backup-") && name.ends_with(".tar.gz") && meta.is_file() {
        fs::remove_file(&path)?;
        let _ = fs::remove_file(Path::new(DIR).join(format!("{name}.sha256")));
        return Ok(format!("Deleted the archive {name}."));
    }
    if name.starts_with("restore-") && meta.is_dir() {
        fs::remove_dir_all(&path)?;
        return Ok(format!("Deleted the folder {name}."));
    }
    bail!("Only archives and unpacked folders are deleted here")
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
            "/var/backups/hosttuner/x",
            "etc",
            "/srv/a'; rm -rf /",
            "/srv/../etc",
            "/srv/$(x)",
        ] {
            assert!(!valid_path(no), "{no}");
        }
        assert!(valid_path("/etc") && valid_path("/srv/my site"));
        let paths = ["/etc".into(), "/srv/my site".into()];
        let text = script(&paths, 7, false, None);
        assert!(text.contains("system '/etc' '/srv/my site' ||") && text.contains("tail -n +8"));
        assert!(!text.contains("pg_dumpall") && !text.contains("scp"));
    }

    #[test]
    fn destinations_are_read_and_shell_signs_refused() {
        let ssh = destination("ssh://backup@10.0.0.2:2222/srv/copies/").unwrap();
        assert_eq!(
            ssh,
            Destination::Ssh {
                login: "backup@10.0.0.2".into(),
                port: 2222,
                dir: "/srv/copies".into()
            }
        );
        let s3 =
            destination("s3://s3.eu-central-1.amazonaws.com/my-bucket/web1?region=eu-central-1");
        assert!(matches!(s3, Ok(Destination::S3 { .. })));
        for no in [
            "host:/dir",
            "ssh://host/dir",
            "ssh://a@h/",
            "ssh://a@h/x';id;'",
            "ssh://-oProxyCommand=x@h/dir",
            "ssh://a@h:x/dir",
            "s3://bucket",
            "s3://h/b?region=$(id)",
        ] {
            assert!(destination(no).is_err(), "{no}");
        }
        let text = script(&["/etc".into()], 3, true, Some(&ssh));
        assert!(text.contains("pg_dumpall") && text.contains("-C \"$d\" dumps"));
        assert!(text.contains("'backup@10.0.0.2:/srv/copies/'"));
    }
}
