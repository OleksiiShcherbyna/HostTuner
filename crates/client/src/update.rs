//! The client updating itself: it asks GitHub for the latest release, downloads the disk image
//! of a newer one, checks it against the release's `SHA256SUMS`, puts the new application in
//! place of the running one and starts it again.
//!
//! The downloads use the system `curl`, the checksums `shasum`, the image `hdiutil` and `ditto`:
//! all of them are part of macOS. Nothing here runs on a server.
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

/// The assets of a release as GitHub describes it: the macOS image and the checksum list.
pub fn read_release(json: &Value) -> Option<Release> {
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
    let (image_name, image) = find(&|n| n.ends_with("-macos-GUI-arm64.dmg"))?;
    let (_, sums) = find(&|n| n == "SHA256SUMS")?;
    Some(Release {
        version,
        image,
        image_name,
        sums,
    })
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
    let out = command
        .arg(url)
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
pub fn highest(releases: &Value) -> Option<Release> {
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(read_release)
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
    Ok(highest(&releases()?))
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

fn sha256(path: &Path) -> Result<String, String> {
    for (program, args) in [("shasum", &["-a", "256"][..]), ("sha256sum", &[][..])] {
        if let Ok(out) = Command::new(program).args(args).arg(path).output()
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
    Err("neither shasum nor sha256sum is available".into())
}

/// Downloads the image into `dir` and checks it. A file that does not match is deleted.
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

/// The `.app` folder the running program lives in, if it runs from one.
pub fn running_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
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

/// Starts `app` a moment from now, after this program has quit.
pub fn relaunch(app: &Path) {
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

    #[test]
    fn a_newer_version_is_seen_even_without_a_mac_image() {
        let releases = serde_json::json!([
            {"tag_name": "v0.2.7", "assets": []},
            {"tag_name": "v0.2.10", "assets": []},
            {"tag_name": "v0.3.0", "draft": true},
        ]);
        assert_eq!(newest_version(&releases).as_deref(), Some("0.2.10"));
        assert!(highest(&releases).is_none());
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
        let r = read_release(&release).unwrap();
        assert_eq!(
            (r.version.as_str(), r.image.as_str()),
            ("0.3.0", "https://github.com/b")
        );
        let without = json!({"tag_name": "v0.3.0", "assets": [release["assets"][1].clone()]});
        assert!(read_release(&without).is_none());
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
        assert_eq!(highest(&list).unwrap().version, "0.2.2");
        assert!(highest(&json!([])).is_none());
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
