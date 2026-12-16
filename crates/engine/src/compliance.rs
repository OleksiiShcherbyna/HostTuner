//! A baseline check in the spirit of the CIS benchmark for Ubuntu and Debian: a selection of its
//! widely used recommendations that can be read without changing anything. It is not the whole
//! benchmark and not a certification, and every output says so.
use serde::Serialize;
use std::{
    collections::BTreeMap,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
};

pub const DISCLAIMER: &str = "A selection of common CIS recommendations for Ubuntu and Debian, read \
without changing anything. It is not the full benchmark and not a certified audit.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Fail,
    /// Could not be read; counts neither way.
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub area: &'static str,
    pub title: String,
    pub want: String,
    pub found: String,
    pub status: Status,
    /// An ID for `cisfix`, when this can be changed and put back.
    pub fix: Option<String>,
    /// Tunewright changed it and can undo that.
    pub applied: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub checks: Vec<Check>,
    pub passed: usize,
    pub failed: usize,
    pub unknown: usize,
}

/// What was read from the host. Tests build this by hand.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Effective settings from `sshd -T`, lowercase keys.
    pub sshd: Option<BTreeMap<String, String>>,
    pub sysctl: BTreeMap<String, String>,
    /// (path, mode, owner uid).
    pub files: Vec<(String, u32, u32)>,
    /// Accounts with uid 0.
    pub roots: Option<Vec<String>>,
    /// Accounts whose password field in the shadow file is empty.
    pub empty_passwords: Option<Vec<String>>,
    pub apparmor: Option<bool>,
    pub firewall: Option<bool>,
    pub time_sync: Option<bool>,
    pub auditd: Option<bool>,
    pub unattended: Option<bool>,
}

/// (key, allowed values, why it matters)
const SYSCTL: [(&str, &[&str], &str); 10] = [
    (
        "kernel.randomize_va_space",
        &["2"],
        "Address space randomisation",
    ),
    (
        "fs.suid_dumpable",
        &["0"],
        "No core dumps of set-uid programs",
    ),
    (
        "net.ipv4.ip_forward",
        &["0"],
        "No routing of other hosts' packets (Docker and routers need it)",
    ),
    (
        "net.ipv4.conf.all.send_redirects",
        &["0"],
        "No ICMP redirects sent",
    ),
    (
        "net.ipv4.conf.all.accept_redirects",
        &["0"],
        "ICMP redirects ignored",
    ),
    (
        "net.ipv6.conf.all.accept_redirects",
        &["0"],
        "IPv6 redirects ignored",
    ),
    (
        "net.ipv4.conf.all.accept_source_route",
        &["0"],
        "Source-routed packets refused",
    ),
    (
        "net.ipv4.conf.all.log_martians",
        &["1"],
        "Impossible addresses are logged",
    ),
    (
        "net.ipv4.conf.all.rp_filter",
        &["1", "2"],
        "Reverse path filtering",
    ),
    ("net.ipv4.tcp_syncookies", &["1"], "SYN flood protection"),
];

/// (path, most permissive mode)
const FILES: [(&str, u32); 7] = [
    ("etc/passwd", 0o644),
    ("etc/group", 0o644),
    ("etc/shadow", 0o640),
    ("etc/gshadow", 0o640),
    ("etc/ssh/sshd_config", 0o600),
    ("etc/crontab", 0o600),
    ("boot/grub/grub.cfg", 0o600),
];

pub fn evaluate(f: &Facts) -> Report {
    let mut checks = Vec::new();
    let mut add = |area, title: &str, want: &str, found: Option<(String, bool)>| {
        let (found, status) = match found {
            Some((text, true)) => (text, Status::Pass),
            Some((text, false)) => (text, Status::Fail),
            None => ("not read".into(), Status::Unknown),
        };
        checks.push(Check {
            area,
            title: title.to_owned(),
            want: want.to_owned(),
            found,
            status,
            fix: None,
            applied: false,
        });
    };
    let ssh = |key: &str, good: &dyn Fn(&str) -> bool| {
        f.sshd.as_ref()?.get(key).map(|v| (v.clone(), good(v)))
    };
    let at_most = |limit: u32| move |v: &str| v.parse::<u32>().is_ok_and(|n| n >= 1 && n <= limit);
    for (key, title, want) in [
        ("permitrootlogin", "Root cannot log in over SSH", "no"),
        ("passwordauthentication", "SSH logins need a key", "no"),
        ("permitemptypasswords", "Empty passwords are refused", "no"),
        ("x11forwarding", "X11 forwarding is off", "no"),
        ("hostbasedauthentication", "Host-based logins are off", "no"),
        (
            "permituserenvironment",
            "Users cannot set the server environment",
            "no",
        ),
        ("ignorerhosts", "rhosts files are ignored", "yes"),
    ] {
        add("SSH", title, want, ssh(key, &|v| v == want));
    }
    add(
        "SSH",
        "Few authentication attempts per connection",
        "4 or fewer",
        ssh("maxauthtries", &at_most(4)),
    );
    add(
        "SSH",
        "Short time to log in",
        "1 to 60 s",
        ssh("logingracetime", &at_most(60)),
    );
    add(
        "SSH",
        "Idle sessions are checked",
        "above 0 s",
        ssh("clientaliveinterval", &|v| {
            v.parse::<u32>().is_ok_and(|n| n > 0)
        }),
    );
    for (key, allowed, title) in SYSCTL {
        add(
            "Kernel",
            title,
            &format!("{key} = {}", allowed.join(" or ")),
            f.sysctl
                .get(key)
                .map(|v| (v.clone(), allowed.contains(&v.as_str()))),
        );
    }
    for (path, limit) in FILES {
        let path = format!("/{path}");
        // A file that does not exist (no crontab, no GRUB) is not a finding.
        if let Some((_, mode, uid)) = f.files.iter().find(|(p, _, _)| *p == path) {
            add(
                "Files",
                &format!("Permissions of {path}"),
                &format!("{limit:o} or stricter, owner root"),
                Some((
                    format!("{mode:o}, uid {uid}"),
                    mode & !limit == 0 && *uid == 0,
                )),
            );
        }
    }
    let names = |list: &[String]| {
        if list.is_empty() {
            "none".to_owned()
        } else {
            list.join(", ")
        }
    };
    add(
        "Accounts",
        "Only root has user id 0",
        "root",
        f.roots
            .as_ref()
            .map(|r| (names(r), r.iter().all(|n| n == "root"))),
    );
    add(
        "Accounts",
        "No account has an empty password",
        "none",
        f.empty_passwords.as_ref().map(|r| (names(r), r.is_empty())),
    );
    for (area, title, value) in [
        ("System", "AppArmor is enabled", f.apparmor),
        ("System", "A firewall is active", f.firewall),
        ("System", "The clock is synchronised", f.time_sync),
        ("System", "The audit daemon (auditd) is running", f.auditd),
        (
            "System",
            "Security updates install by themselves",
            f.unattended,
        ),
    ] {
        add(
            area,
            title,
            "yes",
            value.map(|v| (if v { "yes" } else { "no" }.to_owned(), v)),
        );
    }
    let count = |s| checks.iter().filter(|c| c.status == s).count();
    Report {
        passed: count(Status::Pass),
        failed: count(Status::Fail),
        unknown: count(Status::Unknown),
        checks,
    }
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Reads the host under `root`; commands are run on the real system. Root is needed for `sshd -T`
/// and the shadow file, and without it those checks say "not read".
pub fn gather(root: &Path) -> Facts {
    let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();
    let sshd = output("sshd", &["-T"]).and_then(|text| {
        let map: BTreeMap<String, String> = text
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(k, v)| (k.to_lowercase(), v.to_lowercase()))
            .collect();
        (!map.is_empty()).then_some(map)
    });
    let sysctl = SYSCTL
        .iter()
        .filter_map(|(key, _, _)| {
            let value = read(&format!("proc/sys/{}", key.replace('.', "/")))?;
            Some(((*key).to_owned(), value.trim().to_owned()))
        })
        .collect();
    let files = FILES
        .iter()
        .filter_map(|(path, _)| {
            let m = std::fs::metadata(root.join(path)).ok()?;
            Some((format!("/{path}"), m.permissions().mode() & 0o7777, m.uid()))
        })
        .collect();
    let field = |text: String, wanted: &dyn Fn(&[&str]) -> bool| -> Vec<String> {
        text.lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split(':').collect();
                wanted(&f).then(|| f[0].to_owned())
            })
            .collect()
    };
    let active =
        |unit: &str| output("systemctl", &["is-active", unit]).map(|t| t.trim() == "active");
    let any_active = |units: &[&str]| {
        let states: Vec<bool> = units.iter().filter_map(|u| active(u)).collect();
        (!states.is_empty()).then(|| states.contains(&true))
    };
    // `ufw status` needs root and prints nothing useful without it.
    let ufw = output("ufw", &["status"]).filter(|t| t.starts_with("Status:"));
    let firewall = match ufw {
        Some(t) if t.starts_with("Status: active") => Some(true),
        other => active("firewalld")
            .filter(|a| *a)
            .or(active("nftables").filter(|a| *a))
            .or(other.map(|_| false)),
    };
    Facts {
        sshd,
        sysctl,
        files,
        roots: read("etc/passwd").map(|t| field(t, &|f| f.get(2) == Some(&"0"))),
        empty_passwords: read("etc/shadow")
            .map(|t| field(t, &|f| f.get(1).is_some_and(|p| p.is_empty()))),
        apparmor: read("sys/module/apparmor/parameters/enabled")
            .map(|t| t.trim() == "Y")
            .or(Some(false)),
        firewall,
        time_sync: any_active(&["systemd-timesyncd", "chrony", "ntp", "ntpsec"]),
        auditd: active("auditd"),
        unattended: crate::audit::gather(root).unattended_upgrades,
    }
}

/// The fix that belongs to a check, if there is one.
fn fix_of(check: &Check) -> Option<String> {
    let id = match check.area {
        "Kernel" => format!("sysctl:{}", check.want.split(' ').next()?),
        "Files" => format!("mode:{}", check.title.strip_prefix("Permissions of ")?),
        _ => return None,
    };
    crate::cisfix::known(&id).then_some(id)
}

pub fn run(root: &Path) -> Report {
    let mut report = evaluate(&gather(root));
    for check in &mut report.checks {
        let Some(id) = fix_of(check) else {
            continue;
        };
        check.applied = crate::cisfix::applied(root, &id);
        if check.applied || check.status == Status::Fail {
            check.fix = Some(id);
        }
    }
    report
}

/// The section of the full report.
pub fn markdown(r: &Report) -> String {
    let cell = |t: &str| t.replace('|', "\\|").replace('\n', " ");
    let mut m = format!(
        "\n## Baseline check (CIS selection)\n\n{DISCLAIMER}\n\nPassed: {}, failed: {}, not read: {}.\n\n",
        r.passed, r.failed, r.unknown
    );
    m.push_str("| Result | Area | Check | Wanted | Found |\n|---|---|---|---|---|\n");
    for status in [Status::Fail, Status::Unknown, Status::Pass] {
        for c in r.checks.iter().filter(|c| c.status == status) {
            let word = match c.status {
                Status::Pass => "Pass",
                Status::Fail => "Fail",
                Status::Unknown => "Not read",
            };
            m.push_str(&format!(
                "| {word} | {} | {} | {} | {} |\n",
                c.area,
                cell(&c.title),
                cell(&c.want),
                cell(&c.found)
            ));
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_not_read_is_neither_passed_nor_failed() {
        let empty = evaluate(&Facts::default());
        assert_eq!((empty.passed, empty.failed), (0, 0));
        assert_eq!(empty.unknown, empty.checks.len());

        let facts = Facts {
            sshd: Some(BTreeMap::from([
                ("permitrootlogin".to_owned(), "yes".to_owned()),
                ("maxauthtries".to_owned(), "3".to_owned()),
                ("logingracetime".to_owned(), "0".to_owned()),
            ])),
            files: vec![
                ("/etc/shadow".into(), 0o600, 0),
                ("/etc/passwd".into(), 0o666, 0),
            ],
            roots: Some(vec!["root".into(), "toor".into()]),
            ..Default::default()
        };
        let r = evaluate(&facts);
        let status = |title: &str| {
            r.checks
                .iter()
                .find(|c| c.title.contains(title))
                .map(|c| c.status)
        };
        assert_eq!(status("Root cannot"), Some(Status::Fail));
        assert_eq!(status("Few authentication"), Some(Status::Pass));
        assert_eq!(status("Short time"), Some(Status::Fail));
        assert_eq!(status("/etc/shadow"), Some(Status::Pass));
        assert_eq!(status("/etc/passwd"), Some(Status::Fail));
        assert_eq!(status("user id 0"), Some(Status::Fail));
        assert_eq!(status("/etc/crontab"), None);
        assert!(markdown(&r).contains("not a certified audit"));
    }
}
