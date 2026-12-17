//! People on the server: who there is, their groups and keys, and the access to their folders.
//! Accounts are made without a password, so they are entered with an SSH key only. A person or a
//! key can be removed too, never the one in use, never the last way in, and with a copy kept first.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub home: String,
    pub shell: String,
    pub groups: Vec<String>,
    /// How many keys are in `authorized_keys`.
    pub keys: usize,
    /// Switched off: the account is expired and cannot be entered.
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Accounts {
    pub users: Vec<Account>,
    /// Groups that can be given to a person.
    pub groups: Vec<String>,
}

/// Groups worth offering, with what each gives. Those the server does not have are left out.
pub const OFFERED: [&str; 6] = [
    "sudo",
    "docker",
    "www-data",
    "adm",
    "systemd-journal",
    "users",
];

pub const ACCESS: [&str; 3] = ["private", "team", "public"];

/// Folders whose owner and permissions may be changed. System folders are never touched.
const AREAS: [&str; 4] = ["/var/www", "/srv", "/opt", "/home"];

pub fn valid_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-".contains(c))
}

/// A public key as `authorized_keys` takes it: one line, a known type, no options before it.
pub fn valid_key(key: &str) -> bool {
    let mut words = key.split_whitespace();
    let (Some(kind), Some(body)) = (words.next(), words.next()) else {
        return false;
    };
    key.len() < 2000
        && !key.chars().any(char::is_control)
        && (matches!(kind, "ssh-ed25519" | "ssh-rsa")
            || kind.starts_with("ecdsa-sha2-")
            || kind.starts_with("sk-"))
        && body.len() > 40
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
}

/// `/etc/passwd`: people (and root), not the accounts of services.
pub fn parse_passwd(text: &str) -> Vec<Account> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            let [name, _, uid, _, _, home, shell] = f[..] else {
                return None;
            };
            let uid: u32 = uid.parse().ok()?;
            let person = uid == 0 || (1000..65000).contains(&uid);
            person.then(|| Account {
                name: name.to_owned(),
                uid,
                home: home.to_owned(),
                shell: shell.to_owned(),
                groups: Vec::new(),
                keys: 0,
                locked: false,
            })
        })
        .collect()
}

/// `/etc/group` as (name, members).
pub fn parse_group(text: &str) -> Vec<(String, Vec<String>)> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            let [name, _, _, members] = f[..] else {
                return None;
            };
            Some((
                name.to_owned(),
                members
                    .split(',')
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned)
                    .collect(),
            ))
        })
        .collect()
}

/// The accounts that are expired, from `/etc/shadow`: field 8 is the day of expiry.
pub fn parse_expired(text: &str, today: u64) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            let day: u64 = f.get(7)?.parse().ok()?;
            (day <= today).then(|| f[0].to_owned())
        })
        .collect()
}

pub fn read() -> Result<Accounts> {
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    let groups = parse_group(&std::fs::read_to_string("/etc/group")?);
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        / 86_400;
    // Readable by root only; without it nobody is shown as locked.
    let expired = parse_expired(
        &std::fs::read_to_string("/etc/shadow").unwrap_or_default(),
        today,
    );
    let mut users = parse_passwd(&passwd);
    for user in &mut users {
        user.groups = groups
            .iter()
            .filter(|(_, members)| members.contains(&user.name))
            .map(|(name, _)| name.clone())
            .collect();
        user.keys = std::fs::read_to_string(Path::new(&user.home).join(".ssh/authorized_keys"))
            .map(|t| {
                t.lines()
                    .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                    .count()
            })
            .unwrap_or(0);
        user.locked = expired.contains(&user.name);
    }
    Ok(Accounts {
        users,
        groups: OFFERED
            .iter()
            .filter(|g| groups.iter().any(|(name, _)| name == *g))
            .map(|g| (*g).to_owned())
            .collect(),
    })
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("could not run {program}"))?;
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

fn person(name: &str) -> Result<Account> {
    read()?
        .users
        .into_iter()
        .find(|u| u.name == name)
        .with_context(|| format!("there is no person called {name}"))
}

/// The account whose `sudo` runs this program: switching it off would lock the person out.
fn myself() -> String {
    std::env::var("SUDO_USER").unwrap_or_default()
}

pub fn add(name: &str, sudo: bool, key: &str) -> Result<()> {
    crate::tui::ensure_root()?;
    ensure!(
        valid_name(name),
        "a name is small letters, digits, dot, dash and underscore, at most 32"
    );
    ensure!(valid_key(key), "this is not a public SSH key");
    ensure!(
        std::fs::read_to_string("/etc/passwd")?
            .lines()
            .all(|l| l.split(':').next() != Some(name)),
        "{name} already exists"
    );
    run("useradd", &["--create-home", "--shell", "/bin/bash", name])?;
    add_key(name, key)?;
    if sudo {
        set_group(name, "sudo", true)?;
    }
    Ok(())
}

pub fn add_key(name: &str, key: &str) -> Result<()> {
    crate::tui::ensure_root()?;
    ensure!(valid_key(key), "this is not a public SSH key");
    let user = person(name)?;
    // Written as the person, so a link planted in their home leads nowhere they cannot go.
    let script = "umask 077; mkdir -p \"$HOME/.ssh\" && f=\"$HOME/.ssh/authorized_keys\"; \
                  read -r key; grep -qxF -e \"$key\" \"$f\" 2>/dev/null || \
                  printf '%s\\n' \"$key\" >>\"$f\"";
    let mut child = Command::new("runuser")
        .args(["-u", &user.name, "--", "env"])
        .arg(format!("HOME={}", user.home))
        .args(["sh", "-c", script])
        .stdin(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .context("no input")?
        .write_all(format!("{}\n", key.trim()).as_bytes())?;
    ensure!(child.wait()?.success(), "the key could not be written");
    Ok(())
}

/// Where copies of what is removed here are kept, for people who change their mind.
const REMOVED: &str = "/var/backups/hosttuner/removed";

fn stamp() -> String {
    Command::new("date")
        .arg("+%Y%m%d-%H%M%S")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// Accounts that can be entered by key or have sudo: what is left to get in with.
fn ways_in(accounts: &Accounts, except: &str) -> usize {
    accounts
        .users
        .iter()
        .filter(|u| u.name != except && !u.locked && u.keys > 0 && !u.shell.ends_with("nologin"))
        .count()
}

/// Takes one key out of a person's `authorized_keys`, found by its fingerprint. The file as it
/// was is kept under `/var/backups/hosttuner/removed`.
pub fn remove_key(name: &str, fingerprint: &str) -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        fingerprint.starts_with("SHA256:")
            && fingerprint.len() < 80
            && fingerprint
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+/=:".contains(c)),
        "that is not a key fingerprint"
    );
    let user = person(name)?;
    let path = Path::new(&user.home).join(".ssh/authorized_keys");
    let text = std::fs::read_to_string(&path).context("this person has no keys file")?;
    let mut kept = Vec::new();
    let mut removed = 0;
    for line in text.lines() {
        let trimmed = line.trim();
        let hit = !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && crate::access::fingerprint_of(trimmed).is_some_and(|f| f == fingerprint);
        if hit {
            removed += 1;
        } else {
            kept.push(line);
        }
    }
    ensure!(removed > 0, "that key is not there any more");
    let accounts = read()?;
    if kept
        .iter()
        .all(|l| l.trim().is_empty() || l.trim().starts_with('#'))
    {
        ensure!(
            ways_in(&accounts, name) > 0,
            "this is the last key on the server: nobody could get in after it"
        );
    }
    std::fs::create_dir_all(REMOVED)?;
    let copy = format!("{REMOVED}/keys-{name}-{}", stamp());
    std::fs::write(&copy, &text)?;
    let mut new = kept.join("\n");
    if !new.is_empty() {
        new.push('\n');
    }
    // Written in place: owner, mode and the folder stay as they were.
    std::fs::write(&path, new)?;
    Ok(format!(
        "Removed {removed} key from {name}. The file as it was is in {copy}."
    ))
}

/// Deletes an account. With `home` its folder goes too, after it was packed into
/// `/var/backups/hosttuner/removed`.
pub fn remove_user(name: &str, home: bool) -> Result<String> {
    crate::tui::ensure_root()?;
    let user = person(name)?;
    ensure!(
        user.uid >= 1000,
        "{name} is a system account and is not removed here"
    );
    ensure!(
        name != myself(),
        "you would delete the account you are using"
    );
    let accounts = read()?;
    let has_sudo = user.groups.iter().any(|g| g == "sudo");
    if has_sudo {
        let others = accounts
            .users
            .iter()
            .any(|u| u.name != name && !u.locked && u.groups.iter().any(|g| g == "sudo"));
        ensure!(others, "{name} is the only one with sudo");
    }
    ensure!(
        ways_in(&accounts, name) > 0 || user.keys == 0,
        "{name} holds the last key: nobody could get in after it"
    );
    std::fs::create_dir_all(REMOVED)?;
    let mut note = String::new();
    if home && Path::new(&user.home).is_dir() {
        let archive = format!("{REMOVED}/home-{name}-{}.tar.gz", stamp());
        run(
            "tar",
            &[
                "-czf",
                &archive,
                "-C",
                "/",
                user.home.trim_start_matches('/'),
            ],
        )?;
        note = format!(" The folder was packed into {archive} first.");
    }
    let args: Vec<&str> = if home {
        vec!["--remove", name]
    } else {
        vec![name]
    };
    run("userdel", &args)?;
    Ok(format!("{name} was deleted.{note}"))
}

pub fn set_group(name: &str, group: &str, member: bool) -> Result<()> {
    crate::tui::ensure_root()?;
    ensure!(
        OFFERED.contains(&group),
        "HostTuner does not manage the group {group}"
    );
    let user = person(name)?;
    ensure!(user.uid != 0, "root needs no groups");
    if member {
        return run("usermod", &["--append", "--groups", group, name]);
    }
    if group == "sudo" {
        ensure!(name != myself(), "you would take your own rights away");
        let others = read()?
            .users
            .iter()
            .any(|u| u.name != name && !u.locked && u.groups.iter().any(|g| g == "sudo"));
        ensure!(others, "{name} is the only one with sudo");
    }
    run("gpasswd", &["--delete", name, group])
}

pub fn set_locked(name: &str, locked: bool) -> Result<()> {
    crate::tui::ensure_root()?;
    let user = person(name)?;
    ensure!(user.uid != 0, "root is not switched off here");
    ensure!(name != myself(), "you would lock yourself out");
    run(
        "usermod",
        &["--expiredate", if locked { "1" } else { "" }, name],
    )
}

/// The folder as it may be changed: it exists, is inside the allowed areas, is not reached
/// through a link and holds no login keys.
pub fn allowed_folder(path: &str) -> Result<PathBuf> {
    let real = std::fs::canonicalize(path).with_context(|| format!("there is no {path}"))?;
    ensure!(
        real == Path::new(path),
        "{path} goes through a link; give the real path {}",
        real.display()
    );
    let inside = AREAS
        .iter()
        .any(|area| real.starts_with(area) && real != Path::new(area));
    if !inside
        || real
            .components()
            .any(|c| matches!(c.as_os_str().to_str(), Some(".ssh" | ".gnupg")))
    {
        bail!("only folders inside {} may be changed", AREAS.join(", "));
    }
    Ok(real)
}

/// Gives a folder an owner and one of three kinds of access, for everything inside it.
pub fn set_access(path: &str, owner: &str, group: &str, access: &str) -> Result<()> {
    crate::tui::ensure_root()?;
    let folder = allowed_folder(path)?;
    ensure!(
        valid_name(owner) && valid_name(group),
        "not a user or group name"
    );
    let mode = match access {
        "private" => "u=rwX,go=",
        "team" => "u=rwX,g=rwX,o=",
        "public" => "u=rwX,go=rX",
        _ => bail!("access is private, team or public"),
    };
    let folder = folder.to_str().context("the path is not text")?;
    // Neither follows links met on the way down.
    run("chown", &["-R", "-h", &format!("{owner}:{group}"), folder])?;
    run("chmod", &["-R", mode, folder])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_groups_and_what_is_accepted() {
        let users = parse_passwd(
            "root:x:0:0:root:/root:/bin/bash\nwww-data:x:33:33::/var/www:/usr/sbin/nologin\n\
             a.b:x:1000:1000::/home/a.b:/bin/bash\nnobody:x:65534:65534::/:/bin/false\n",
        );
        let names: Vec<&str> = users.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["root", "a.b"]);
        assert_eq!(parse_group("sudo:x:27:a,b\n")[0].1, ["a", "b"]);
        assert_eq!(
            parse_expired("a:!:1:0:9:7::1:\nb:!:1:0:9:7:::\n", 100),
            ["a"]
        );
        assert!(valid_name("a.bolotnyi") && !valid_name("-x") && !valid_name("A"));
        let key = format!("ssh-ed25519 {} me@laptop", "A".repeat(68));
        assert!(valid_key(&key));
        assert!(!valid_key(&format!("command=\"x\" {key}")));
        assert!(!valid_key("ssh-ed25519 short"));
        assert!(!valid_key(&format!("{key}\nssh-rsa x")));
        assert!(allowed_folder("/etc").is_err() && allowed_folder("/home").is_err());
    }
}
