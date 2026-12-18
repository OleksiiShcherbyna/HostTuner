//! The client updating itself: it asks GitHub for the latest release, downloads the package of a
//! newer one for this system (a disk image on a Mac, a `.tar.gz` on Linux, a `.zip` on Windows),
//! checks it against the release's `SHA256SUMS`, puts the new files in place of the running ones
//! and starts the program again.
//!
//! Only tools that come with the system are used: `curl` and `tar` (all three systems have them),
//! `shasum` or `sha256sum` (Mac, Linux) or `certutil` (Windows), and on a Mac `hdiutil`, `ditto`.
//! Nothing here runs on a server.
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const REPO: &str = "OleksiiShcherbyna/HostTuner";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub image: String,
    pub image_name: String,
    pub sums: String,
}

/// `v0.2.1` or `0.2.1` as numbers; anything else is not a version.
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    matches!((parse_version(current), parse_version(latest)), (Some(c), Some(l)) if l > c)
}

/// The end of the name of the package that this system can install by itself, if there is one.
pub fn package_suffix() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("-macos-GUI-arm64.dmg")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("-linux-GUI-x86_64.tar.gz")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("-windows-GUI-x86_64.zip")
    } else {
        None
    }
}

/// The assets of a release as GitHub describes it: the package ending in `suffix` and the
/// checksum list.
pub fn read_release(json: &Value, suffix: &str) -> Option<Release> {
    let version = json["tag_name"]
        .as_str()?
        .trim_start_matches('v')
        .to_owned();
    parse_version(&version)?;
    let assets = json["assets"].as_array()?;
    let find = |pick: &dyn Fn(&str) -> bool| {
        assets.iter().find_map(|a| {
            let name = a["name"].as_str().filter(|n| pick(n))?;
            Some((
                name.to_owned(),
                a["browser_download_url"].as_str()?.to_owned(),
            ))
        })
    };
    let (image_name, image) = find(&|n| n.ends_with(suffix))?;
    let (_, sums) = find(&|n| n == "SHA256SUMS")?;
    Some(Release {
        version,
        image,
        image_name,
        sums,
    })
}

/// A child program without a console window flashing up, which a window program would show on Windows.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn curl(url: &str, to: Option<&Path>) -> Result<Vec<u8>, String> {
    // Only our own repository on GitHub, and only over HTTPS.
    if !url.starts_with("https://api.github.com/repos/") && !url.starts_with("https://github.com/")
    {
        return Err("refused: not a GitHub address".into());
    }
    let mut command = Command::new("curl");
    command.args([
        "-fsSL",
        "--proto",
        "=https",
        "--max-time",
        "600",
        "-H",
        "Accept: application/vnd.github+json",
    ]);
    if let Some(to) = to {
        command.arg("-o").arg(to);
    }
    let out = quiet(command.arg(url))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

/// The highest version among the published releases that have the files this client needs.
/// GitHub's own "latest" is the one made last, and builds finish in any order.
pub fn highest(releases: &Value, suffix: &str) -> Option<Release> {
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| read_release(r, suffix))
        .max_by_key(|r| parse_version(&r.version))
}

/// The highest published version, whatever files its release has.
pub fn newest_version(releases: &Value) -> Option<String> {
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?.trim_start_matches('v');
            Some((parse_version(tag)?, tag.to_owned()))
        })
        .max_by_key(|(number, _)| *number)
        .map(|(_, tag)| tag)
}

fn releases() -> Result<Value, String> {
    let body = curl(
        &format!("https://api.github.com/repos/{REPO}/releases?per_page=30"),
        None,
    )?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

pub fn latest_version() -> Result<Option<String>, String> {
    Ok(newest_version(&releases()?))
}

pub fn latest() -> Result<Option<Release>, String> {
    let Some(suffix) = package_suffix() else {
        return Ok(None);
    };
    Ok(highest(&releases()?, suffix))
}

/// The checksum a `SHA256SUMS` file lists for `name`.
pub fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
    })
}

/// The hash in what `certutil -hashfile` prints: a line about the file, the hash (older versions
/// write it in pairs of digits with spaces), a closing line.
fn parse_certutil(text: &str) -> Option<String> {
    text.lines().skip(1).find_map(|line| {
        let hash: String = line.split_whitespace().collect();
        (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

fn sha256(path: &Path) -> Result<String, String> {
    for (program, args) in [("shasum", &["-a", "256"][..]), ("sha256sum", &[][..])] {
        if let Ok(out) = quiet(Command::new(program).args(args).arg(path)).output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            return text
                .split_whitespace()
                .next()
                .map(str::to_ascii_lowercase)
                .ok_or_else(|| "no checksum".into());
        }
    }
    if let Ok(out) = quiet(
        Command::new("certutil")
            .arg("-hashfile")
            .arg(path)
            .arg("SHA256"),
    )
    .output()
        && out.status.success()
    {
        return parse_certutil(&String::from_utf8_lossy(&out.stdout))
            .ok_or_else(|| "no checksum".into());
    }
    Err("no program to compute a checksum is available".into())
}

/// Downloads the package into `dir` and checks it. A file that does not match is deleted.
pub fn download(release: &Release, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let sums = String::from_utf8_lossy(&curl(&release.sums, None)?).into_owned();
    let expected = checksum_for(&sums, &release.image_name)
        .ok_or("the release lists no checksum for its image")?;
    let image = dir.join(&release.image_name);
    curl(&release.image, Some(&image))?;
    if sha256(&image)? != expected {
        let _ = std::fs::remove_file(&image);
        return Err("the downloaded image does not match its checksum".into());
    }
    Ok(image)
}

/// What a release package of Linux or Windows holds beside the program: the server files.
fn has_server_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("HostTuner-") && name.contains("-linux-TUI-")
        })
    })
}

/// Where the running program lives, if it can replace itself there: the `.app` folder on a Mac;
/// on Linux and Windows the program file in the folder of an unpacked release (the server files
/// stand beside it) that this person may write to. A build made from the sources, or one installed
/// by a package manager, is left alone.
pub fn running_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    if cfg!(target_os = "macos") {
        let app = exe.ancestors().nth(3)?;
        return (app.extension()? == "app").then(|| app.to_path_buf());
    }
    package_suffix()?;
    let dir = exe.parent()?;
    if !has_server_files(dir) {
        return None;
    }
    let probe = dir.join(format!(".update-probe-{}", crate::random_hex(3)));
    std::fs::write(&probe, b"").ok()?;
    let _ = std::fs::remove_file(&probe);
    Some(exe)
}

/// Removes what an update on Windows left behind: the program file that was running then.
pub fn clean_leftovers() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().ends_with(".exe.old") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Puts the files of `src` into `dst`. Everything is copied under a temporary name first, so that
/// a failure changes nothing; then the names are switched. On Windows a running program cannot be
/// overwritten but can be renamed, so the old file steps aside (`.old`) and is removed later.
/// Server files of other versions are removed, the new ones having taken their place.
pub fn install_files(src: &Path, dst: &Path) -> Result<(), String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        if entry.path().is_file() {
            names.push(entry.file_name());
        }
    }
    if !names
        .iter()
        .any(|n| n.to_string_lossy().contains("-linux-TUI-"))
    {
        return Err("the package holds no server files".into());
    }
    let temp = |name: &std::ffi::OsStr| dst.join(format!(".{}.new", name.to_string_lossy()));
    let copied: Result<(), String> = names.iter().try_for_each(|name| {
        std::fs::copy(src.join(name), temp(name))
            .map(|_| ())
            .map_err(|e| format!("{e} (is {} writable?)", dst.display()))
    });
    if let Err(e) = copied {
        for name in &names {
            let _ = std::fs::remove_file(temp(name));
        }
        return Err(e);
    }
    for name in &names {
        let target = dst.join(name);
        if cfg!(windows) && target.exists() {
            let old = dst.join(format!("{}.old", name.to_string_lossy()));
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&target, &old).map_err(|e| e.to_string())?;
        }
        std::fs::rename(temp(name), &target).map_err(|e| e.to_string())?;
    }
    if let Ok(entries) = std::fs::read_dir(dst) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let text = name.to_string_lossy();
            if text.starts_with("HostTuner-")
                && text.contains("-linux-TUI-")
                && !names.contains(&name)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}

/// Unpacks a package of Linux (`.tar.gz`) or Windows (`.zip`; `tar` there reads it too) and
/// returns the folder with the files: the package's one top folder, or the place itself.
fn unpack(package: &Path, into: &Path) -> Result<PathBuf, String> {
    let flags = if package.extension().is_some_and(|e| e == "zip") {
        "-xf"
    } else {
        "-xzf"
    };
    run(
        "tar",
        &[
            std::ffi::OsStr::new(flags),
            package.as_os_str(),
            std::ffi::OsStr::new("-C"),
            into.as_os_str(),
        ],
    )?;
    let mut folders = Vec::new();
    let mut files = 0;
    for entry in std::fs::read_dir(into)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        if entry.path().is_dir() {
            folders.push(entry.path());
        } else {
            files += 1;
        }
    }
    Ok(match (files, folders.len()) {
        (0, 1) => folders.remove(0),
        _ => into.to_path_buf(),
    })
}

/// Replaces the running program and the server files beside it with those of `package`.
fn install_package(package: &Path, exe: &Path) -> Result<(), String> {
    let dst = exe.parent().ok_or("the program has no folder")?;
    let place = std::env::temp_dir().join(format!("htc-update-{}", crate::random_hex(4)));
    std::fs::create_dir_all(&place).map_err(|e| e.to_string())?;
    let result = unpack(package, &place).and_then(|src| install_files(&src, dst));
    let _ = std::fs::remove_dir_all(&place);
    let _ = std::fs::remove_file(package);
    result
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let out = quiet(Command::new(program).args(args))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run {program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Puts the application from `image` in place of `app`, keeping the old one until the new one
/// is in place. After this the caller starts the new program and quits.
pub fn install(image: &Path, app: &Path) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return install_package(image, app);
    }
    use std::ffi::OsStr;
    let parent = app.parent().ok_or("the application has no folder")?;
    let mount = std::env::temp_dir().join(format!("twc-update-{}", crate::random_hex(4)));
    std::fs::create_dir_all(&mount).map_err(|e| e.to_string())?;
    run(
        "hdiutil",
        &[
            OsStr::new("attach"),
            OsStr::new("-nobrowse"),
            OsStr::new("-readonly"),
            OsStr::new("-mountpoint"),
            mount.as_os_str(),
            image.as_os_str(),
        ],
    )?;
    let result = (|| {
        let fresh = mount.join("HostTuner.app");
        if !fresh.is_dir() {
            return Err("the image holds no HostTuner.app".to_owned());
        }
        let staged = parent.join(".HostTuner-new.app");
        let old = parent.join(".HostTuner-old.app");
        let _ = std::fs::remove_dir_all(&staged);
        let _ = std::fs::remove_dir_all(&old);
        run("ditto", &[fresh.as_os_str(), staged.as_os_str()])
            .map_err(|e| format!("{e} (is {} writable?)", parent.display()))?;
        let _ = run(
            "xattr",
            &[
                OsStr::new("-dr"),
                OsStr::new("com.apple.quarantine"),
                staged.as_os_str(),
            ],
        );
        std::fs::rename(app, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&staged, app) {
            // Put the old one back; a half-updated application is worse than an old one.
            let _ = std::fs::rename(&old, app);
            return Err(e.to_string());
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = run(
        "hdiutil",
        &[
            OsStr::new("detach"),
            OsStr::new("-force"),
            mount.as_os_str(),
        ],
    );
    let _ = std::fs::remove_dir(&mount);
    let _ = std::fs::remove_file(image);
    result
}

/// Starts `app` (the program file on Linux and Windows) a moment from now, after this program has
/// quit.
/// Starts the new app after this process has quit. The helper is deliberately not waited for: the
/// caller exits right away, and the shell waits a second so that the old window is gone first.
pub fn relaunch(app: &Path) {
    if !cfg!(target_os = "macos") {
        // The new file is in the old one's place; the old process ends right after this.
        let _ = quiet(&mut Command::new(app))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        return;
    }
    let _ = Command::new("sh")
        .arg("-c")
        .arg("sleep 1; exec open \"$0\"")
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MAC: &str = "-macos-GUI-arm64.dmg";

    #[test]
    fn each_system_finds_its_own_package() {
        let release = json!({
            "tag_name": "v0.3.3",
            "assets": [
                {"name": "HostTuner-0.3.3-macos-GUI-arm64.dmg", "browser_download_url": "https://github.com/m"},
                {"name": "HostTuner-0.3.3-linux-GUI-x86_64.tar.gz", "browser_download_url": "https://github.com/l"},
                {"name": "HostTuner-0.3.3-windows-GUI-x86_64.zip", "browser_download_url": "https://github.com/w"},
                {"name": "SHA256SUMS", "browser_download_url": "https://github.com/c"},
            ]
        });
        let url = |suffix| read_release(&release, suffix).unwrap().image;
        assert_eq!(url("-linux-GUI-x86_64.tar.gz"), "https://github.com/l");
        assert_eq!(url("-windows-GUI-x86_64.zip"), "https://github.com/w");
        assert_eq!(url(MAC), "https://github.com/m");
    }

    #[cfg(unix)]
    #[test]
    fn a_tar_package_is_unpacked_and_installed() {
        let root = std::env::temp_dir().join(format!("htc-update-test-{}", crate::random_hex(6)));
        let (pack, dst) = (
            root.join("HostTuner-0.3.3-linux-GUI-x86_64"),
            root.join("app"),
        );
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(pack.join("htc"), "new").unwrap();
        std::fs::write(pack.join("HostTuner-0.3.3-linux-TUI-x86_64"), "new").unwrap();
        std::fs::write(dst.join("htc"), "old").unwrap();
        let archive = root.join("p.tar.gz");
        run(
            "tar",
            &[
                "-czf".as_ref(),
                archive.as_os_str(),
                "-C".as_ref(),
                root.as_os_str(),
                "HostTuner-0.3.3-linux-GUI-x86_64".as_ref(),
            ],
        )
        .unwrap();
        install_package(&archive, &dst.join("htc")).unwrap();
        assert_eq!(std::fs::read_to_string(dst.join("htc")).unwrap(), "new");
        assert!(dst.join("HostTuner-0.3.3-linux-TUI-x86_64").is_file());
        assert!(!archive.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn certutil_output_is_read() {
        let hash = "ab".repeat(32);
        let spaced: Vec<String> = hash
            .as_bytes()
            .chunks(2)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect();
        let text = format!(
            "SHA256 hash of f.zip:\r\n{}\r\nCertUtil: -hashfile command completed successfully.\r\n",
            spaced.join(" ")
        );
        assert_eq!(parse_certutil(&text), Some(hash));
        assert_eq!(parse_certutil("nothing here"), None);
    }

    #[test]
    fn new_files_replace_old_ones_and_stale_server_files_go() {
        let root = std::env::temp_dir().join(format!("htc-update-test-{}", crate::random_hex(6)));
        let (src, dst) = (root.join("src"), root.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        for (dir, name, text) in [
            (&dst, "htc", "old"),
            (&dst, "HostTuner-0.3.2-linux-TUI-x86_64", "old"),
            (&dst, "notes.txt", "mine"),
            (&src, "htc", "new"),
            (&src, "HostTuner-0.3.3-linux-TUI-x86_64", "new"),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        install_files(&src, &dst).unwrap();
        let read = |n: &str| std::fs::read_to_string(dst.join(n)).unwrap();
        assert_eq!(read("htc"), "new");
        assert_eq!(read("HostTuner-0.3.3-linux-TUI-x86_64"), "new");
        assert!(!dst.join("HostTuner-0.3.2-linux-TUI-x86_64").exists());
        assert_eq!(read("notes.txt"), "mine");
        // No temporary names are left, and a package without server files is refused.
        assert!(!dst.join(".htc.new").exists());
        std::fs::remove_file(src.join("HostTuner-0.3.3-linux-TUI-x86_64")).unwrap();
        assert!(install_files(&src, &dst).is_err());
        assert_eq!(read("htc"), "new");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_newer_version_is_seen_even_without_a_mac_image() {
        let releases = serde_json::json!([
            {"tag_name": "v0.2.7", "assets": []},
            {"tag_name": "v0.2.10", "assets": []},
            {"tag_name": "v0.3.0", "draft": true},
        ]);
        assert_eq!(newest_version(&releases).as_deref(), Some("0.2.10"));
        assert!(highest(&releases, MAC).is_none());
    }

    #[test]
    fn versions_compare_as_numbers_not_as_text() {
        assert!(is_newer("0.2.1", "v0.10.0"));
        assert!(is_newer("0.2.1", "0.2.2"));
        assert!(!is_newer("0.2.1", "0.2.1"));
        assert!(!is_newer("0.2.1", "0.2.0"));
        assert!(!is_newer("0.2.1", "latest"));
        assert_eq!(parse_version("v1.2.3.4"), None);
    }

    #[test]
    fn a_release_needs_the_image_and_the_checksums() {
        let release = json!({
            "tag_name": "v0.3.0",
            "assets": [
                {"name": "tw-0.3.0-x86_64-linux-musl", "browser_download_url": "https://github.com/a"},
                {"name": "HostTuner-0.3.0-macos-GUI-arm64.dmg", "browser_download_url": "https://github.com/b"},
                {"name": "SHA256SUMS", "browser_download_url": "https://github.com/c"},
            ]
        });
        let r = read_release(&release, MAC).unwrap();
        assert_eq!(
            (r.version.as_str(), r.image.as_str()),
            ("0.3.0", "https://github.com/b")
        );
        let without = json!({"tag_name": "v0.3.0", "assets": [release["assets"][1].clone()]});
        assert!(read_release(&without, MAC).is_none());
    }

    #[test]
    fn the_highest_version_wins_whatever_the_order_and_prereleases_are_skipped() {
        let make = |tag: &str, pre: bool| {
            json!({
                "tag_name": tag, "prerelease": pre, "draft": false,
                "assets": [
                    {"name": format!("HostTuner-{}-macos-GUI-arm64.dmg", tag.trim_start_matches('v')), "browser_download_url": "https://github.com/b"},
                    {"name": "SHA256SUMS", "browser_download_url": "https://github.com/c"},
                ]
            })
        };
        let list = json!([
            make("v0.1.4", false),
            make("v0.10.0", true),
            make("v0.2.2", false),
            make("v0.2.1", false)
        ]);
        assert_eq!(highest(&list, MAC).unwrap().version, "0.2.2");
        assert!(highest(&json!([]), MAC).is_none());
    }

    #[test]
    fn the_checksum_is_looked_up_by_exact_name() {
        let hash = "a".repeat(64);
        let sums = format!(
            "{hash}  HostTuner-0.3.0-macos-GUI-arm64.dmg\n{}  other\n",
            "b".repeat(64)
        );
        assert_eq!(
            checksum_for(&sums, "HostTuner-0.3.0-macos-GUI-arm64.dmg"),
            Some(hash)
        );
        assert_eq!(checksum_for(&sums, "HostTuner-0.3.0"), None);
        assert_eq!(checksum_for("short  file", "file"), None);
    }

    #[test]
    fn only_github_addresses_are_fetched() {
        assert!(curl("https://evil.example/x", None).is_err());
        assert!(curl("http://github.com/x", None).is_err());
    }
}
