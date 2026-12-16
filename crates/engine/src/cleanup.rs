//! What can be removed to get disk space back, how much it is and what exactly would go; then
//! removing the chosen kinds. Only things that are caches, leftovers or old logs, each found by
//! the same rule when listed and when removed. Docker volumes are never touched.
use crate::diskspace::{Cleanable, parse_docker_df, parse_journal_usage, parse_size};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// In the order they are shown.
pub const CLEANUPS: [&str; 14] = [
    "apt-cache",
    "unused-packages",
    "journal",
    "old-logs",
    "big-logs",
    "docker-logs",
    "crash-dumps",
    "temp-files",
    "user-caches",
    "snap-old",
    "docker-cache",
    "docker-images",
    "docker-unused",
    "docker-containers",
];

/// These can take away something a person still wants.
const CAREFUL: [&str; 8] = [
    "unused-packages",
    "old-logs",
    "big-logs",
    "docker-logs",
    "temp-files",
    "user-caches",
    "docker-unused",
    "docker-containers",
];

/// Folders inside a home directory that programs fill again by themselves.
const CACHES: [&str; 6] = [
    ".cache/pip",
    ".npm/_cacache",
    ".cache/yarn",
    ".cache/go-build",
    ".cargo/registry/cache",
    ".composer/cache",
];

/// Smaller than this is not worth a line.
const WORTH: u64 = 1_000_000;
const JOURNAL_KEEP: u64 = 200 * 1024 * 1024;

#[derive(Default)]
struct Found {
    bytes: u64,
    count: usize,
    items: Vec<String>,
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs a command that changes something and fails loudly.
fn must(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("NEEDRESTART_MODE", "l")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("could not start {program}"))?;
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

pub fn human(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 {
            return format!("{n:.1} {unit}");
        }
        n /= 1024.0;
    }
    format!("{n:.1} TB")
}

/// The files a cleanup of kind `id` works on, under `root`. `find` never follows a symbolic
/// link here, neither to list nor to delete.
fn expression(id: &str, root: &Path) -> Option<(Vec<PathBuf>, Vec<&'static str>)> {
    let at = |p: &str| root.join(p);
    let (folders, rule): (Vec<PathBuf>, Vec<&str>) = match id {
        "old-logs" => (
            vec![at("var/log")],
            vec![
                "-type",
                "f",
                "(",
                "-name",
                "*.gz",
                "-o",
                "-name",
                "*.xz",
                "-o",
                "-name",
                "*.zst",
                "-o",
                "-name",
                "*.old",
                "-o",
                "-name",
                "*.[0-9]",
                ")",
                // The journal has its own limit, and sysstat keeps history under such names.
                "-not",
                "-path",
                "*/journal/*",
                "-not",
                "-path",
                "*/sysstat/*",
            ],
        ),
        "big-logs" => (
            vec![at("var/log")],
            vec![
                "-type",
                "f",
                "(",
                "-name",
                "*.log",
                "-o",
                "-name",
                "*.json",
                ")",
                "-size",
                "+100M",
                "-not",
                "-path",
                "*/journal/*",
            ],
        ),
        "docker-logs" => (
            vec![at("var/lib/docker/containers")],
            vec!["-type", "f", "-name", "*-json.log", "-size", "+10M"],
        ),
        "crash-dumps" => (
            vec![at("var/crash"), at("var/lib/systemd/coredump")],
            vec!["-type", "f"],
        ),
        "temp-files" => (
            vec![at("var/tmp")],
            vec![
                "-type",
                "f",
                "-mtime",
                "+30",
                "-atime",
                "+30",
                "-not",
                "-path",
                "*/systemd-private-*",
            ],
        ),
        _ => return None,
    };
    let folders: Vec<PathBuf> = folders.into_iter().filter(|f| real_folder(f)).collect();
    Some((folders, rule))
}

/// A folder that is what it says: no link anywhere on the way.
fn real_folder(path: &Path) -> bool {
    path.is_dir() && fs::canonicalize(path).is_ok_and(|real| real == path)
}

fn find(folders: &[PathBuf], rule: &[&str], action: &[&str]) -> Result<String> {
    if folders.is_empty() {
        return Ok(String::new());
    }
    let out = Command::new("find")
        .args(folders)
        .arg("-xdev")
        .args(rule)
        .args(action)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("find is not available")?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn files(folders: &[PathBuf], rule: &[&str]) -> Vec<(u64, String)> {
    let mut list: Vec<(u64, String)> = find(folders, rule, &["-printf", "%s\t%p\n"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (n, p) = l.split_once('\t')?;
            Some((n.parse().ok()?, p.to_owned()))
        })
        .collect();
    list.sort_by_key(|f| std::cmp::Reverse(f.0));
    list
}

fn summed(list: Vec<(u64, String)>) -> Found {
    Found {
        bytes: list.iter().map(|f| f.0).sum(),
        count: list.len(),
        items: list
            .iter()
            .take(8)
            .map(|(n, p)| format!("{p} · {}", human(*n)))
            .collect(),
    }
}

/// (user, folder) of every cache in a home directory.
fn user_caches() -> Vec<(String, PathBuf)> {
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let mut found = Vec::new();
    for line in passwd.lines() {
        let f: Vec<&str> = line.split(':').collect();
        let [name, _, uid, _, _, home, _] = f[..] else {
            continue;
        };
        let Ok(uid) = uid.parse::<u32>() else {
            continue;
        };
        if uid != 0 && !(1000..65534).contains(&uid) {
            continue;
        }
        for cache in CACHES {
            let path = Path::new(home).join(cache);
            if real_folder(&path) {
                found.push((name.to_owned(), path));
            }
        }
    }
    found
}

/// `snap list --all`: (name, revision) of the old revisions snap keeps.
pub fn parse_disabled_snaps(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|l| {
            l.split_whitespace()
                .last()
                .is_some_and(|n| n.contains("disabled"))
        })
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (name, _, rev) = (f.next()?, f.next()?, f.next()?);
            Some((name.to_owned(), rev.to_owned()))
        })
        .collect()
}

/// What `apt-get autoremove` would take, unless it would take the running kernel or the way in.
fn unused_packages() -> Vec<String> {
    let text = run("apt-get", &["-s", "autoremove"]).unwrap_or_default();
    let names: Vec<String> = crate::updates::parse_removals(&text)
        .into_iter()
        .map(|p| p.name)
        .collect();
    let running = run("uname", &["-r"]).unwrap_or_default().trim().to_owned();
    if safe_to_autoremove(&names, &running) {
        names
    } else {
        Vec::new()
    }
}

pub fn safe_to_autoremove(names: &[String], running: &str) -> bool {
    !running.is_empty()
        && !names
            .iter()
            .any(|n| n.contains(running) || (crate::updates::PROTECTED.contains(&n.as_str())))
}

/// (type, size, reclaimable). `docker system df` is slow with many images, so it is asked once.
type DockerDf = [(String, u64, u64)];

fn reclaimable(df: &DockerDf, kind: &str) -> u64 {
    df.iter().find(|r| r.0 == kind).map_or(0, |r| r.2)
}

fn lines(program: &str, args: &[&str]) -> Vec<String> {
    run(program, args)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn listed(bytes: u64, items: Vec<String>) -> Found {
    Found {
        bytes,
        count: items.len(),
        items: items.into_iter().take(8).collect(),
    }
}

fn look(id: &str, docker: &DockerDf) -> Found {
    if let Some((folders, rule)) = expression(id, Path::new("/")) {
        return summed(files(&folders, &rule));
    }
    match id {
        "apt-cache" => summed(files(
            &[PathBuf::from("/var/cache/apt/archives")],
            &["-type", "f", "-name", "*.deb"],
        )),
        "unused-packages" => {
            let names = unused_packages();
            if names.is_empty() {
                return Found::default();
            }
            let mut args = vec!["-W", "-f", "${Installed-Size}\n"];
            args.extend(names.iter().map(String::as_str));
            let kib: u64 = lines("dpkg-query", &args)
                .iter()
                .filter_map(|l| l.parse::<u64>().ok())
                .sum();
            listed(kib * 1024, names)
        }
        // Only what is above the size it is trimmed to counts.
        "journal" => {
            let used = run("journalctl", &["--disk-usage"])
                .and_then(|t| parse_journal_usage(&t))
                .unwrap_or(0);
            Found {
                bytes: used.saturating_sub(JOURNAL_KEEP),
                ..Default::default()
            }
        }
        "user-caches" => {
            let mut found = Found::default();
            let mut sizes = Vec::new();
            for (_, path) in user_caches() {
                let size: u64 = files(std::slice::from_ref(&path), &["-type", "f"])
                    .iter()
                    .map(|f| f.0)
                    .sum();
                found.bytes += size;
                if size > 0 {
                    sizes.push((size, path.display().to_string()));
                }
            }
            sizes.sort_by_key(|f| std::cmp::Reverse(f.0));
            found.count = sizes.len();
            found.items = sizes
                .iter()
                .take(8)
                .map(|(n, p)| format!("{p} · {}", human(*n)))
                .collect();
            found
        }
        "snap-old" => {
            let old = parse_disabled_snaps(&run("snap", &["list", "--all"]).unwrap_or_default());
            let bytes = old
                .iter()
                .filter_map(|(n, r)| {
                    fs::metadata(format!("/var/lib/snapd/snaps/{n}_{r}.snap")).ok()
                })
                .map(|m| m.len())
                .sum();
            listed(
                bytes,
                old.iter()
                    .map(|(n, r)| format!("{n} (revision {r})"))
                    .collect(),
            )
        }
        "docker-cache" => Found {
            bytes: reclaimable(docker, "Build Cache"),
            ..Default::default()
        },
        "docker-images" => {
            let rows = lines(
                "docker",
                &[
                    "images",
                    "-f",
                    "dangling=true",
                    "--format",
                    "{{.ID}} {{.Size}}",
                ],
            );
            let bytes = rows
                .iter()
                .filter_map(|l| parse_size(l.split_whitespace().nth(1)?))
                .sum();
            listed(bytes, rows)
        }
        "docker-unused" => {
            let names = lines(
                "docker",
                &["images", "--format", "{{.Repository}}:{{.Tag}} · {{.Size}}"],
            );
            listed(reclaimable(docker, "Images"), names)
        }
        "docker-containers" => {
            let names = lines(
                "docker",
                &[
                    "ps",
                    "-a",
                    "-f",
                    "status=exited",
                    "-f",
                    "status=created",
                    "-f",
                    "status=dead",
                    "--format",
                    "{{.Names}} · {{.Status}}",
                ],
            );
            listed(reclaimable(docker, "Containers"), names)
        }
        _ => Found::default(),
    }
}

/// Everything worth cleaning. Changes nothing.
pub fn scan() -> Vec<Cleanable> {
    let docker = run("docker", &["system", "df", "--format", "{{json .}}"])
        .map(|t| parse_docker_df(&t))
        .unwrap_or_default();
    // Each kind is counted on its own: side by side.
    std::thread::scope(|scope| {
        let looking: Vec<_> = CLEANUPS
            .iter()
            .map(|id| {
                let docker = &docker;
                (id, scope.spawn(move || look(id, docker)))
            })
            .collect();
        looking
            .into_iter()
            .filter_map(|(id, found)| {
                let found = found.join().ok()?;
                // Stopped containers take little, but are what one looks for.
                let worth = found.bytes > WORTH || (*id == "docker-containers" && found.count > 0);
                worth.then(|| Cleanable {
                    id: (*id).to_owned(),
                    bytes: found.bytes,
                    careful: CAREFUL.contains(id),
                    count: found.count,
                    items: found.items,
                })
            })
            .collect()
    })
}

/// Empties a file without following a link that may have taken its place.
fn truncate(path: &str) -> Result<()> {
    let file = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("could not open {path}"))?;
    ensure!(file.metadata()?.is_file(), "{path} is not a file");
    file.set_len(0)?;
    Ok(())
}

fn remove(id: &str, root: &Path) -> Result<()> {
    if let Some((folders, rule)) = expression(id, root) {
        if matches!(id, "big-logs" | "docker-logs") {
            for (_, path) in files(&folders, &rule) {
                truncate(&path)?;
            }
        } else {
            find(&folders, &rule, &["-delete"])?;
        }
        return Ok(());
    }
    match id {
        "apt-cache" => must("apt-get", &["clean"]),
        "unused-packages" => {
            ensure!(
                !unused_packages().is_empty(),
                "apt would remove the running kernel or a system package; nothing was removed"
            );
            must(
                "apt-get",
                &["-o", "DPkg::Lock::Timeout=60", "autoremove", "-y"],
            )
        }
        "journal" => must("journalctl", &["--vacuum-size=200M"]),
        // As the owner of the folder, so that nothing placed there can reach further.
        "user-caches" => {
            for (user, path) in user_caches() {
                let path = path.to_string_lossy();
                must(
                    "runuser",
                    &[
                        "-u",
                        &user,
                        "--",
                        "find",
                        &path,
                        "-xdev",
                        "-mindepth",
                        "1",
                        "-delete",
                    ],
                )?;
            }
            Ok(())
        }
        "snap-old" => {
            for (name, rev) in
                parse_disabled_snaps(&run("snap", &["list", "--all"]).unwrap_or_default())
            {
                must("snap", &["remove", &name, &format!("--revision={rev}")])?;
            }
            Ok(())
        }
        "docker-cache" => must("docker", &["builder", "prune", "-f"]),
        "docker-images" => must("docker", &["image", "prune", "-f"]),
        "docker-unused" => must("docker", &["image", "prune", "-a", "-f"]),
        "docker-containers" => must("docker", &["container", "prune", "-f"]),
        _ => anyhow::bail!("Unknown cleanup"),
    }
}

fn free_on_root() -> u64 {
    run("df", &["-P", "-B1", "/"])
        .and_then(|t| t.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok())
        .unwrap_or(0)
}

/// Does the chosen cleanups; one that fails does not stop the others.
pub fn clean(chosen: &[String]) -> Result<String> {
    ensure!(!chosen.is_empty(), "Nothing is chosen");
    for id in chosen {
        ensure!(CLEANUPS.contains(&id.as_str()), "Unknown cleanup `{id}`");
    }
    let before = free_on_root();
    let mut report = String::new();
    let mut failed = 0;
    // Stopped containers go first, so their images count as unused.
    for id in CLEANUPS
        .iter()
        .rev()
        .filter(|id| chosen.iter().any(|c| c == *id))
    {
        match remove(id, Path::new("/")) {
            Ok(()) => report.push_str(&format!("{id}: done\n")),
            Err(e) => {
                failed += 1;
                report.push_str(&format!("{id}: {e:#}\n"));
            }
        }
    }
    ensure!(failed < chosen.len(), "Nothing was cleaned:\n{report}");
    report.push_str(&format!(
        "Freed on /: {}",
        human(free_on_root().saturating_sub(before))
    ));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_named_cleanups_run() {
        assert!(clean(&[]).is_err());
        assert!(clean(&["rm -rf /".to_owned()]).is_err());
        assert!(clean(&["journal".to_owned(), "volumes".to_owned()]).is_err());
    }

    #[test]
    fn old_logs_go_and_live_ones_and_linked_places_stay() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let log = root.join("var/log");
        fs::create_dir_all(log.join("sysstat")).unwrap();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep.gz"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, log.join("link")).unwrap();
        for name in ["syslog", "syslog.1", "auth.log.2.gz", "sysstat/sa.1"] {
            fs::write(log.join(name), "x").unwrap();
        }
        remove("old-logs", &root).unwrap();
        assert!(!log.join("syslog.1").exists() && !log.join("auth.log.2.gz").exists());
        assert!(log.join("syslog").exists() && log.join("sysstat/sa.1").exists());
        assert!(outside.join("keep.gz").exists());
        // A link in the place of the folder itself is not entered.
        fs::create_dir_all(root.join("var")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("var/crash")).unwrap();
        remove("crash-dumps", &root).unwrap();
        assert!(outside.join("keep.gz").exists());
        assert!(truncate(log.join("link").to_str().unwrap()).is_err());
    }

    #[test]
    fn autoremove_never_takes_the_running_kernel() {
        let names = |n: &str| vec![n.to_owned()];
        assert!(safe_to_autoremove(
            &names("linux-image-6.8.0-90-generic"),
            "6.8.0-111-generic"
        ));
        assert!(!safe_to_autoremove(
            &names("linux-image-6.8.0-111-generic"),
            "6.8.0-111-generic"
        ));
        assert!(!safe_to_autoremove(
            &names("openssh-server"),
            "6.8.0-111-generic"
        ));
        assert!(!safe_to_autoremove(&names("mc"), ""));
    }

    #[test]
    fn only_disabled_revisions_of_snaps_are_old() {
        let text = "Name Version Rev Tracking Publisher Notes\ncore20 1 100 latest/stable c base,disabled\ncore20 2 101 latest/stable c base\n";
        assert_eq!(
            parse_disabled_snaps(text),
            [("core20".to_owned(), "100".to_owned())]
        );
    }
}
