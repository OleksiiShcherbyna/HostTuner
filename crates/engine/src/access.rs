//! Who can get into this server and what stands in the way: login accounts, the SSH keys they
//! accept, the effective SSH settings, recent logins and failures, fail2ban, and the firewall.
//! Reading changes nothing. Changing a firewall rule is `firewall_rule`, after a typed word.
use serde::Serialize;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Key {
    pub kind: String,
    pub fingerprint: String,
    pub comment: String,
    /// The line has options in front (`command=`, `from=`): a restricted key.
    pub restricted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct User {
    pub name: String,
    pub uid: u32,
    pub shell: String,
    pub sudo: bool,
    pub keys: Vec<Key>,
    /// The account has a password that can be used (not locked, not empty-locked).
    pub password: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rule {
    pub number: u32,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Firewall {
    /// `ufw`, `nftables`, `iptables` or `none`.
    pub tool: String,
    pub active: bool,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Access {
    pub users: Vec<User>,
    pub ssh: Vec<(String, String)>,
    pub failed_total: u32,
    pub failed_top: Vec<(String, u32)>,
    pub logins: Vec<String>,
    pub fail2ban: Option<String>,
    pub firewall: Firewall,
}

fn output(program: &str, args: &[&str], input: Option<&str>) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Accounts that can log in: root, and people (uid from 1000) with a real shell.
pub fn parse_passwd(text: &str) -> Vec<(String, u32, String, String)> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            let shell = f.get(6)?.to_string();
            let login =
                !(shell.ends_with("nologin") || shell.ends_with("/false") || shell.is_empty());
            ((uid == 0 || uid >= 1000) && uid != 65534 && login).then(|| {
                (
                    f[0].to_owned(),
                    uid,
                    shell,
                    f.get(5).unwrap_or(&"").to_string(),
                )
            })
        })
        .collect()
}

/// Members of the groups that may use sudo.
pub fn sudo_members(group_file: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in group_file.lines() {
        let f: Vec<&str> = line.split(':').collect();
        if f.len() >= 4 && ["sudo", "admin", "wheel"].contains(&f[0]) {
            out.extend(f[3].split(',').filter(|m| !m.is_empty()).map(str::to_owned));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// `256 SHA256:abc comment (ED25519)` of `ssh-keygen -lf`.
pub fn parse_fingerprint(line: &str) -> Option<(String, String, String)> {
    let mut parts = line.split_whitespace();
    let _bits = parts.next()?;
    let fp = parts.next()?.to_owned();
    let rest: Vec<&str> = parts.collect();
    let kind = rest
        .last()
        .map(|k| k.trim_matches(|c| c == '(' || c == ')').to_owned())
        .unwrap_or_default();
    let comment = rest[..rest.len().saturating_sub(1)].join(" ");
    fp.starts_with("SHA256:").then_some((fp, comment, kind))
}

/// The fingerprint `ssh-keygen` prints for one line of `authorized_keys`.
pub fn fingerprint_of(line: &str) -> Option<String> {
    let printed = output("ssh-keygen", &["-lf", "-"], Some(&format!("{line}\n")))?;
    parse_fingerprint(printed.lines().next()?).map(|(fp, _, _)| fp)
}

fn keys_of(home: &str) -> Vec<Key> {
    let path = Path::new(home).join(".ssh/authorized_keys");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            let restricted = !["ssh-", "ecdsa-", "sk-"]
                .iter()
                .any(|p| line.starts_with(p));
            let printed = output("ssh-keygen", &["-lf", "-"], Some(&format!("{line}\n")))?;
            let (fingerprint, comment, kind) = parse_fingerprint(printed.lines().next()?)?;
            Some(Key {
                kind,
                fingerprint,
                comment,
                restricted,
            })
        })
        .collect()
}

/// Which accounts have a usable password: the second field of /etc/shadow is a hash.
pub fn password_set(shadow: &str, name: &str) -> bool {
    shadow
        .lines()
        .find_map(|l| {
            let mut f = l.split(':');
            (f.next()? == name).then(|| f.next().unwrap_or(""))
        })
        .is_some_and(|h| h.len() > 1 && !h.starts_with('!') && !h.starts_with('*'))
}

/// The SSH settings worth looking at, from `sshd -T`.
pub fn parse_sshd(text: &str) -> Vec<(String, String)> {
    const WANTED: [&str; 7] = [
        "port",
        "permitrootlogin",
        "passwordauthentication",
        "pubkeyauthentication",
        "permitemptypasswords",
        "maxauthtries",
        "x11forwarding",
    ];
    WANTED
        .iter()
        .filter_map(|k| {
            text.lines().find_map(|l| {
                let (key, value) = l.split_once(' ')?;
                (key == *k).then(|| (key.to_owned(), value.trim().to_owned()))
            })
        })
        .collect()
}

/// Failed SSH logins in the journal text: the total and the addresses with most of them.
pub fn parse_failures(text: &str) -> (u32, Vec<(String, u32)>) {
    let mut total = 0;
    let mut by: std::collections::BTreeMap<String, u32> = Default::default();
    for line in text.lines() {
        if !(line.contains("Failed password")
            || line.contains("Invalid user")
            || line.contains("authentication failure"))
        {
            continue;
        }
        total += 1;
        let ip = line
            .split(" from ")
            .nth(1)
            .and_then(|r| r.split_whitespace().next())
            .or_else(|| {
                line.split("rhost=")
                    .nth(1)
                    .and_then(|r| r.split_whitespace().next())
            });
        if let Some(ip) =
            ip.filter(|i| i.chars().all(|c| c.is_ascii_hexdigit() || ".:".contains(c)))
        {
            *by.entry(ip.to_owned()).or_default() += 1;
        }
    }
    let mut top: Vec<(String, u32)> = by.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    top.truncate(5);
    (total, top)
}

/// `ufw status numbered`.
pub fn parse_ufw(text: &str) -> Firewall {
    let active = text.lines().any(|l| l.trim() == "Status: active");
    let rules = text
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix('[')?;
            let (n, text) = rest.split_once(']')?;
            Some(Rule {
                number: n.trim().parse().ok()?,
                text: text.split_whitespace().collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    Firewall {
        tool: "ufw".into(),
        active,
        rules,
    }
}

fn firewall() -> Firewall {
    if let Some(text) =
        output("ufw", &["status", "numbered"], None).filter(|t| t.contains("Status:"))
    {
        return parse_ufw(&text);
    }
    if let Some(text) = output("nft", &["list", "ruleset"], None).filter(|t| !t.trim().is_empty()) {
        return Firewall {
            tool: "nftables".into(),
            active: true,
            rules: vec![Rule {
                number: 1,
                text: format!("{} lines of rules", text.lines().count()),
            }],
        };
    }
    Firewall {
        tool: "none".into(),
        ..Default::default()
    }
}

pub fn read() -> Access {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let group = std::fs::read_to_string("/etc/group").unwrap_or_default();
    let shadow = std::fs::read_to_string("/etc/shadow").unwrap_or_default();
    let sudoers = sudo_members(&group);
    let users = parse_passwd(&passwd)
        .into_iter()
        .map(|(name, uid, shell, home)| User {
            sudo: uid == 0 || sudoers.contains(&name),
            keys: keys_of(&home),
            password: password_set(&shadow, &name),
            name,
            uid,
            shell,
        })
        .collect();
    // The slow ones side by side: the journal of a day under attack alone takes seconds.
    std::thread::scope(|scope| {
        let journal = scope.spawn(|| {
            output(
                "journalctl",
                // By the name the daemon logs under: much faster than by unit.
                &[
                    "-t",
                    "sshd",
                    "-t",
                    "sshd-session",
                    "--since",
                    "24 hours ago",
                    "--no-pager",
                    "-o",
                    "cat",
                ],
                None,
            )
            .unwrap_or_default()
        });
        let last = scope.spawn(|| output("last", &["-n", "12", "-F", "-w"], None));
        let fail2ban = scope.spawn(|| output("fail2ban-client", &["status"], None));
        let sshd = scope.spawn(|| output("sshd", &["-T"], None));
        let firewall = firewall();
        let (failed_total, failed_top) = parse_failures(&journal.join().unwrap_or_default());
        let logins = last
            .join()
            .ok()
            .flatten()
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with("reboot") && !l.starts_with("wtmp"))
            .map(str::to_owned)
            .collect();
        let fail2ban = fail2ban
            .join()
            .ok()
            .flatten()
            .filter(|t| t.contains("Jail"))
            .map(|t| t.lines().map(str::trim).collect::<Vec<_>>().join(" · "));
        Access {
            users,
            ssh: parse_sshd(&sshd.join().ok().flatten().unwrap_or_default()),
            failed_total,
            failed_top,
            logins,
            fail2ban,
            firewall,
        }
    })
}

/// The port SSH listens on now; a rule for it is never removed or denied from here.
pub fn ssh_port() -> u16 {
    parse_sshd(&output("sshd", &["-T"], None).unwrap_or_default())
        .iter()
        .find(|(k, _)| k == "port")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(22)
}

/// `allow` or `deny` for a port and protocol, or `delete` of such a rule.
pub fn firewall_args(
    action: &str,
    port: u16,
    proto: &str,
    ssh: u16,
) -> Result<Vec<String>, String> {
    if port == 0 {
        return Err("A port from 1 to 65535".into());
    }
    if !["tcp", "udp"].contains(&proto) {
        return Err("The protocol is tcp or udp".into());
    }
    let spec = format!("{port}/{proto}");
    match action {
        "allow" => Ok(vec!["allow".into(), spec]),
        "deny" | "delete" if port == ssh => Err(format!(
            "Port {port} is the way into this server (SSH); it is never closed from here"
        )),
        "deny" => Ok(vec!["deny".into(), spec]),
        // Deleting by rule text keeps the numbers from shifting under the person.
        "delete" => Ok(vec![
            "--force".into(),
            "delete".into(),
            "allow".into(),
            spec,
        ]),
        _ => Err("Unknown action".into()),
    }
}

/// Runs `ufw` with arguments built by `firewall_args`; only when ufw is active.
pub fn firewall_rule(args: &[String]) -> anyhow::Result<String> {
    anyhow::ensure!(
        firewall().active && firewall().tool == "ufw",
        "ufw is not active on this server; turn the firewall on first (see Security)"
    );
    let out = Command::new("ufw")
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    anyhow::ensure!(
        out.status.success(),
        "ufw failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_and_root_can_log_in_but_service_accounts_cannot() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1::/usr/sbin:/usr/sbin/nologin\nquix:x:1000:1000:Q:/home/quix:/bin/bash\nnobody:x:65534:65534::/nonexistent:/usr/sbin/nologin\nbackup:x:1001:1001::/home/b:/bin/false\n";
        let names: Vec<String> = parse_passwd(passwd).into_iter().map(|u| u.0).collect();
        assert_eq!(names, ["root", "quix"]);
        assert_eq!(
            sudo_members("sudo:x:27:quix,ann\nadmin:x:110:ann\nstaff:x:50:zed\n"),
            ["ann", "quix"]
        );
    }

    #[test]
    fn a_key_is_known_by_its_fingerprint() {
        let (fp, comment, kind) =
            parse_fingerprint("256 SHA256:AbC+/1 me@laptop (ED25519)").unwrap();
        assert_eq!(
            (fp.as_str(), comment.as_str(), kind.as_str()),
            ("SHA256:AbC+/1", "me@laptop", "ED25519")
        );
        assert!(parse_fingerprint("not a key").is_none());
        assert!(password_set(
            "a:$6$x$y:1::::::\nb:!:1::::::\nc:*:1::::::\n",
            "a"
        ));
        assert!(!password_set(
            "a:$6$x$y:1::::::\nb:!:1::::::\nc:*:1::::::\n",
            "b"
        ));
        assert!(!password_set("a:$6$x$y:1::::::", "zed"));
    }

    #[test]
    fn failed_logins_are_counted_by_address() {
        let text = "Failed password for root from 1.2.3.4 port 5 ssh2\nInvalid user bob from 1.2.3.4 port 9\nFailed password for x from 5.6.7.8 port 1 ssh2\nAccepted publickey for q from 9.9.9.9\n";
        let (n, top) = parse_failures(text);
        assert_eq!(n, 3);
        assert_eq!(top[0], ("1.2.3.4".to_owned(), 2));
        let s = parse_sshd(
            "port 22\npermitrootlogin without-password\npasswordauthentication no\nfoo bar\n",
        );
        assert_eq!(s.len(), 3);
        assert_eq!(s[1].1, "without-password");
    }

    #[test]
    fn the_ufw_table_is_read_and_ssh_is_never_closed() {
        let f = parse_ufw(
            "Status: active\n\n     To                         Action      From\n     --                         ------      ----\n[ 1] 22/tcp                     ALLOW IN    Anywhere\n[ 2] 443                        ALLOW IN    Anywhere\n",
        );
        assert!(f.active);
        assert_eq!(f.rules.len(), 2);
        assert_eq!(f.rules[1].text, "443 ALLOW IN Anywhere");
        assert!(!parse_ufw("Status: inactive\n").active);
        assert!(firewall_args("deny", 22, "tcp", 22).is_err());
        assert!(firewall_args("delete", 2222, "tcp", 2222).is_err());
        assert_eq!(
            firewall_args("allow", 8080, "tcp", 22).unwrap(),
            ["allow", "8080/tcp"]
        );
        assert!(firewall_args("allow", 0, "tcp", 22).is_err());
        assert!(firewall_args("allow", 80, "icmp", 22).is_err());
        assert!(firewall_args("flush", 80, "tcp", 22).is_err());
    }
}
