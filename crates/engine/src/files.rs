//! A file browser for a server: looking is allowed anywhere, changing only in places that hold
//! data (the same rules as for deleting, `disktree::allowed`). Nothing is ever overwritten.
use crate::disktree;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, chown, lchown},
    path::{Path, PathBuf},
};

/// The most that is moved through the window in one go.
pub const MAX_TRANSFER: u64 = 20 * 1024 * 1024;
const MAX_VIEW: u64 = 200 * 1024;
const MAX_ENTRIES: usize = 3000;

#[derive(Debug, Serialize)]
pub struct Item {
    pub name: String,
    /// `dir`, `file`, `link` or `other`.
    pub kind: &'static str,
    /// A link that leads to a folder opens like one.
    pub folder: bool,
    pub size: u64,
    pub mode: String,
    pub owner: String,
    pub group: String,
    pub modified: i64,
}

#[derive(Debug, Serialize)]
pub struct Listing {
    pub path: String,
    pub entries: Vec<Item>,
    /// Entries left out of a huge folder.
    pub more: usize,
    /// Whether things may be created here.
    pub writable: bool,
}

#[derive(Debug, Serialize)]
pub struct View {
    pub path: String,
    pub size: u64,
    pub binary: bool,
    pub truncated: bool,
    /// The whole file is here as it is, and it may be changed.
    pub editable: bool,
    pub text: String,
}

/// `id -> name` from the lines of `/etc/passwd` or `/etc/group`.
fn names(file: &str) -> HashMap<u32, String> {
    fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            let id = f.nth(1)?.parse().ok()?;
            Some((id, name.to_owned()))
        })
        .collect()
}

/// `rwxr-xr-x`, with `s` and `t` where they are set.
pub fn mode_text(mode: u32) -> String {
    let mut text: Vec<char> = (0..9)
        .map(|i| {
            if mode & (0o400 >> i) != 0 {
                ['r', 'w', 'x'][i % 3]
            } else {
                '-'
            }
        })
        .collect();
    for (bit, at, letter) in [(0o4000, 2, 's'), (0o2000, 5, 's'), (0o1000, 8, 't')] {
        if mode & bit != 0 {
            text[at] = if text[at] == 'x' {
                letter
            } else {
                letter.to_ascii_uppercase()
            };
        }
    }
    text.into_iter().collect()
}

/// An absolute path without `..` or control characters.
fn plain(path: &str) -> Result<&Path> {
    let p = Path::new(path);
    ensure!(
        p.is_absolute()
            && !path.chars().any(char::is_control)
            && !path.split('/').any(|s| s == ".."),
        "Give a full path"
    );
    Ok(p)
}

pub fn list(path: &str) -> Result<Listing> {
    let folder = plain(path)?;
    let real = fs::canonicalize(folder).with_context(|| format!("there is no {path}"))?;
    let (users, groups) = (names("/etc/passwd"), names("/etc/group"));
    let name_of = |map: &HashMap<u32, String>, id: u32| {
        map.get(&id).cloned().unwrap_or_else(|| id.to_string())
    };
    let mut entries: Vec<Item> = fs::read_dir(&real)
        .with_context(|| format!("could not open {path}"))?
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let kind = meta.file_type();
            let kind = if kind.is_dir() {
                "dir"
            } else if kind.is_file() {
                "file"
            } else if kind.is_symlink() {
                "link"
            } else {
                "other"
            };
            Some(Item {
                name: e.file_name().to_string_lossy().into_owned(),
                folder: kind == "dir" || (kind == "link" && e.path().is_dir()),
                kind,
                size: meta.len(),
                mode: mode_text(meta.mode()),
                owner: name_of(&users, meta.uid()),
                group: name_of(&groups, meta.gid()),
                modified: meta.mtime(),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let more = entries.len().saturating_sub(MAX_ENTRIES);
    entries.truncate(MAX_ENTRIES);
    let path = real.to_string_lossy().into_owned();
    Ok(Listing {
        writable: disktree::allowed(&format!("{}/x", path.trim_end_matches('/'))),
        path,
        entries,
        more,
    })
}

/// Opens a regular file for reading; never waits on a pipe or a device.
fn open_file(path: &str) -> Result<(fs::File, u64)> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(plain(path)?)
        .with_context(|| format!("could not open {path}"))?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "{path} is not a file");
    Ok((file, meta.len()))
}

pub fn view(path: &str) -> Result<View> {
    let (file, size) = open_file(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_VIEW).read_to_end(&mut bytes)?;
    let binary = bytes.contains(&0);
    Ok(View {
        path: path.to_owned(),
        size,
        binary,
        truncated: size > MAX_VIEW,
        editable: !binary
            && size <= MAX_VIEW
            && std::str::from_utf8(&bytes).is_ok()
            && changeable(path).is_ok_and(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_file())),
        text: if binary {
            String::new()
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        },
    })
}

pub fn read(path: &str) -> Result<Vec<u8>> {
    let (file, _) = open_file(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_TRANSFER + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_TRANSFER,
        "{path} is larger than {} MB: copy it with scp",
        MAX_TRANSFER / 1024 / 1024
    );
    Ok(bytes)
}

/// The path as it may be changed: its folder is reached without tricks and the rules for data
/// allow it. The last part is taken as it is, so a link is changed itself and not its target.
pub fn changeable(path: &str) -> Result<PathBuf> {
    let p = plain(path)?;
    let (Some(folder), Some(name)) = (p.parent(), p.file_name()) else {
        bail!("{path} cannot be changed");
    };
    let real = fs::canonicalize(folder)
        .with_context(|| format!("there is no {}", folder.display()))?
        .join(name);
    ensure!(
        real.to_str().is_some_and(disktree::allowed),
        "{path} belongs to the system: it is only shown here"
    );
    Ok(real)
}

fn free(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path).is_err(),
        "{} is there already; nothing was overwritten",
        path.display()
    );
    Ok(())
}

/// What is created belongs to whoever owns the folder it is in.
fn adopt(path: &Path) -> Result<()> {
    let folder = fs::metadata(path.parent().context("no folder")?)?;
    lchown(path, Some(folder.uid()), Some(folder.gid()))?;
    Ok(())
}

pub fn make_folder(path: &str) -> Result<String> {
    let path = changeable(path)?;
    free(&path)?;
    fs::create_dir(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    adopt(&path)?;
    Ok(format!("Created {}", path.display()))
}

pub fn put(path: &str, content: &[u8]) -> Result<String> {
    ensure!(
        content.len() as u64 <= MAX_TRANSFER,
        "The file is too large"
    );
    let path = changeable(path)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| {
            format!(
                "{} is there already or cannot be created; nothing was overwritten",
                path.display()
            )
        })?;
    let folder = fs::metadata(path.parent().context("no folder")?)?;
    std::os::unix::fs::fchown(&file, Some(folder.uid()), Some(folder.gid()))?;
    file.write_all(content)?;
    file.set_permissions(fs::Permissions::from_mode(0o644))?;
    Ok(format!("Uploaded {}", path.display()))
}

/// Moves or renames; with `copy`, the original stays.
pub fn transfer(from: &str, to: &str, copy: bool) -> Result<String> {
    // Copying reads anywhere that may be listed, but moving takes away.
    let source = if copy {
        let p = plain(from)?;
        ensure!(
            !from.split('/').any(|s| s == ".ssh" || s == ".gnupg") && from != "/etc/shadow",
            "Keys and passwords are not copied from here"
        );
        fs::canonicalize(p).with_context(|| format!("there is no {from}"))?
    } else {
        changeable(from)?
    };
    // Onto a folder means into it, as in any file manager.
    let into = Path::new(to).is_dir();
    let target = match source.file_name() {
        Some(name) if into => changeable(&Path::new(to).join(name).to_string_lossy())?,
        _ => changeable(to)?,
    };
    free(&target)?;
    ensure!(
        !target.starts_with(&source),
        "A folder cannot go into itself"
    );
    let mut command = std::process::Command::new(if copy { "cp" } else { "mv" });
    if copy {
        // Owners and permissions stay; links are copied as links.
        command.arg("-a");
    }
    let status = command
        .arg("--")
        .args([&source, &target])
        .status()
        .context("could not start")?;
    ensure!(status.success(), "Not done");
    Ok(format!(
        "{} {} to {}",
        if copy { "Copied" } else { "Moved" },
        source.display(),
        target.display()
    ))
}

pub fn delete(path: &str) -> Result<String> {
    let real = changeable(path)?;
    disktree::remove(real.to_str().context("unexpected path")?)
}

/// Writes new contents into an existing file. Owner and permissions stay; the old version is
/// kept in `/var/backups/tunewright/edits`, where only root can read it (never beside the
/// file: a web server would hand out a copy of a configuration as plain text).
pub fn save(path: &str, content: &[u8]) -> Result<String> {
    ensure!(content.len() as u64 <= MAX_VIEW, "The file is too large");
    let path = changeable(path)?;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .with_context(|| format!("could not open {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file(),
        "{} is not a file",
        path.display()
    );
    let mut old = Vec::new();
    file.read_to_end(&mut old)?;
    let kept = keep(&path, &old)?;
    file.set_len(0)?;
    file.rewind()?;
    file.write_all(content)?;
    Ok(format!(
        "Saved {}. The version before is in {}",
        path.display(),
        kept.display()
    ))
}

fn keep(path: &Path, old: &[u8]) -> Result<PathBuf> {
    let dir = Path::new("/var/backups/tunewright/edits");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let name = path.file_name().context("no name")?.to_string_lossy();
    let kept = dir.join(format!("{stamp}-{name}"));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&kept)?
        .write_all(old)?;
    Ok(kept)
}

/// Several files, or folders, of one folder as a `.tar.gz`; links stay links.
pub fn pack(paths: &[String]) -> Result<(String, Vec<u8>)> {
    let mut folder = None;
    let mut names = Vec::new();
    for path in paths {
        let p = plain(path)?;
        let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
            bail!("{path} cannot be packed");
        };
        ensure!(
            folder.is_none_or(|f| f == parent),
            "Choose things from one folder"
        );
        folder = Some(parent);
        names.push(name);
    }
    let mut child = std::process::Command::new("tar")
        .args(["-czf", "-", "-C"])
        .arg(folder.context("Nothing is chosen")?)
        .arg("--")
        .args(&names)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("tar is not available")?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .context("no output")?
        .take(MAX_TRANSFER + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_TRANSFER {
        let _ = child.kill();
        let _ = child.wait();
        bail!(
            "This is larger than {} MB even packed: copy it with scp",
            MAX_TRANSFER / 1024 / 1024
        );
    }
    ensure!(child.wait()?.success(), "tar could not read everything");
    let name = match names.as_slice() {
        [one] => format!("{}.tar.gz", one.to_string_lossy()),
        _ => "files.tar.gz".to_owned(),
    };
    Ok((name, bytes))
}

/// `755`, `640`: three octal digits, without the special bits.
pub fn set_mode(path: &str, mode: &str) -> Result<String> {
    ensure!(
        mode.len() == 3 && mode.chars().all(|c| ('0'..='7').contains(&c)),
        "Permissions are three digits, such as 644 or 755"
    );
    let path = changeable(path)?;
    ensure!(
        !fs::symlink_metadata(&path)?.file_type().is_symlink(),
        "A link has no permissions of its own"
    );
    fs::set_permissions(
        &path,
        fs::Permissions::from_mode(u32::from_str_radix(mode, 8)?),
    )?;
    Ok(format!("{} is now {mode}", path.display()))
}

/// Gives a file or folder another owner (`user` or `user:group`), without following links.
pub fn set_owner(path: &str, owner: &str) -> Result<String> {
    let path = changeable(path)?;
    let (user, group) = owner.split_once(':').unwrap_or((owner, ""));
    let find = |file: &str, name: &str| {
        names(file)
            .into_iter()
            .find(|(_, n)| n == name)
            .map(|(id, _)| id)
            .with_context(|| format!("there is no {name}"))
    };
    let uid = find("/etc/passwd", user)?;
    let gid = if group.is_empty() {
        None
    } else {
        Some(find("/etc/group", group)?)
    };
    if fs::symlink_metadata(&path)?.file_type().is_symlink() {
        lchown(&path, Some(uid), gid)?;
    } else {
        chown(&path, Some(uid), gid)?;
    }
    Ok(format!("{} now belongs to {owner}", path.display()))
}

pub fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn decode(text: &str) -> Result<Vec<u8>> {
    STANDARD
        .decode(text.trim())
        .context("the file contents could not be read")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contents_survive_the_journey() {
        for bytes in [&b""[..], b"a", b"ab", b"abc", b"abcd", &[0, 255, 128, 7, 1]] {
            assert_eq!(decode(&encode(bytes)).unwrap(), bytes);
        }
        assert_eq!(encode(b"abcd"), "YWJjZA==");
        assert!(decode("a!").is_err());
    }

    #[test]
    fn permissions_read_like_ls() {
        assert_eq!(mode_text(0o755), "rwxr-xr-x");
        assert_eq!(mode_text(0o4750), "rwsr-x---");
        assert_eq!(mode_text(0o1666), "rw-rw-rwT");
    }

    #[test]
    fn a_folder_is_listed_and_the_system_is_not_changed() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.txt"), "hello").unwrap();
        fs::create_dir(dir.path().join("a")).unwrap();
        let found = list(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(
            found
                .entries
                .iter()
                .map(|e| (e.name.as_str(), e.kind))
                .collect::<Vec<_>>(),
            [("a", "dir"), ("b.txt", "file")]
        );
        let text = view(dir.path().join("b.txt").to_str().unwrap()).unwrap();
        assert_eq!((text.text.as_str(), text.binary), ("hello", false));
        assert!(view("/dev/zero").is_err());
        for system in [
            "/etc/passwd",
            "/usr/bin/ls",
            "/var/www",
            "/home/x/.ssh/y",
            "relative",
        ] {
            assert!(changeable(system).is_err(), "{system}");
        }
    }
}
