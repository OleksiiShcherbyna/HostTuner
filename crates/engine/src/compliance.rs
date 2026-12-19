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
    /// HostTuner changed it and can undo that.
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
    /// `/etc/login.defs`: key to value.
    pub login_defs: Option<BTreeMap<String, String>>,
    /// Mount options by mount point, from `/proc/mounts`.
    pub mounts: Option<BTreeMap<String, Vec<String>>>,
    /// (module, can still be loaded): `false` means it is switched off or does not exist.
    pub modules: Vec<(String, bool)>,
    /// Active services and sockets that are old or rarely needed.
    pub legacy_units: Option<Vec<String>>,
    /// Installed clear-text or legacy packages.
    pub legacy_packages: Option<Vec<String>>,
    /// System accounts (uid under 1000, not root) that can log in with a shell.
    pub shell_accounts: Option<Vec<String>>,
    pub duplicate_uids: Option<Vec<String>>,
    pub ctrl_alt_del_masked: Option<bool>,
    pub logging: Option<bool>,
    /// `Some(true)` when sudoers sets `use_pty`.
    pub sudo_pty: Option<bool>,
}

/// Modules that CIS wants switched off.
const MODULES: [&str; 10] = [
    "cramfs", "freevxfs", "hfs", "hfsplus", "jffs2", "udf", "dccp", "sctp", "rds", "tipc",
];

/// Services and sockets that send data in clear text or are rarely needed on a server.
const LEGACY_UNITS: [&str; 14] = [
    "telnet",
    "rsh",
    "rlogin",
    "rexec",
    "tftpd",
    "xinetd",
    "ypserv",
    "talk",
    "avahi-daemon",
    "cups",
    "snmpd",
    "rpcbind",
    "vsftpd",
    "isc-dhcp-server",
];

const LEGACY_PACKAGES: [&str; 11] = [
    "telnet",
    "rsh-client",
    "rsh-server",
    "talk",
    "talkd",
    "nis",
    "xinetd",
    "tftpd",
    "tftp",
    "ypserv",
    "ypbind",
];

/// (key, allowed values, why it matters)
const SYSCTL: &[(&str, &[&str], &str)] = &[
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
        "net.ipv4.conf.default.send_redirects",
        &["0"],
        "No ICMP redirects sent (new interfaces)",
    ),
    (
        "net.ipv4.conf.all.accept_redirects",
        &["0"],
        "ICMP redirects ignored",
    ),
    (
        "net.ipv4.conf.default.accept_redirects",
        &["0"],
        "ICMP redirects ignored (new interfaces)",
    ),
    (
        "net.ipv4.conf.all.secure_redirects",
        &["0"],
        "Even redirects from gateways are ignored",
    ),
    (
        "net.ipv6.conf.all.accept_redirects",
        &["0"],
        "IPv6 redirects ignored",
    ),
    (
        "net.ipv6.conf.default.accept_redirects",
        &["0"],
        "IPv6 redirects ignored (new interfaces)",
    ),
    (
        "net.ipv4.conf.all.accept_source_route",
        &["0"],
        "Source-routed packets refused",
    ),
    (
        "net.ipv4.conf.default.accept_source_route",
        &["0"],
        "Source-routed packets refused (new interfaces)",
    ),
    (
        "net.ipv6.conf.all.accept_source_route",
        &["0"],
        "IPv6 source-routed packets refused",
    ),
    (
        "net.ipv4.conf.all.log_martians",
        &["1"],
        "Impossible addresses are logged",
    ),
    (
        "net.ipv4.conf.default.log_martians",
        &["1"],
        "Impossible addresses are logged (new interfaces)",
    ),
    (
        "net.ipv4.conf.all.rp_filter",
        &["1", "2"],
        "Reverse path filtering",
    ),
    (
        "net.ipv4.conf.default.rp_filter",
        &["1", "2"],
        "Reverse path filtering (new interfaces)",
    ),
    ("net.ipv4.tcp_syncookies", &["1"], "SYN flood protection"),
    (
        "net.ipv4.icmp_echo_ignore_broadcasts",
        &["1"],
        "Broadcast pings are ignored",
    ),
    (
        "net.ipv4.icmp_ignore_bogus_error_responses",
        &["1"],
        "Bogus ICMP errors are ignored",
    ),
    (
        "kernel.yama.ptrace_scope",
        &["1", "2", "3"],
        "A process cannot trace unrelated ones",
    ),
    (
        "kernel.dmesg_restrict",
        &["1"],
        "Only root reads the kernel log",
    ),
    (
        "kernel.kptr_restrict",
        &["1", "2"],
        "Kernel addresses are hidden from users",
    ),
    (
        "kernel.unprivileged_bpf_disabled",
        &["1", "2"],
        "Users cannot load BPF programs",
    ),
    (
        "fs.protected_hardlinks",
        &["1"],
        "No hard links to files you do not own",
    ),
    (
        "fs.protected_symlinks",
        &["1"],
        "Symbolic links in sticky folders are not followed blindly",
    ),
    (
        "fs.protected_regular",
        &["1", "2"],
        "Files in sticky folders are not opened by others' tricks",
    ),
    (
        "fs.protected_fifos",
        &["1", "2"],
        "Pipes in sticky folders are not opened by others' tricks",
    ),
];

/// (path, most permissive mode)
const FILES: [(&str, u32); 17] = [
    ("etc/passwd", 0o644),
    ("etc/group", 0o644),
    ("etc/shadow", 0o640),
    ("etc/gshadow", 0o640),
    ("etc/passwd-", 0o644),
    ("etc/group-", 0o644),
    ("etc/shadow-", 0o640),
    ("etc/gshadow-", 0o640),
    ("etc/ssh/sshd_config", 0o600),
    ("etc/sudoers", 0o440),
    ("etc/crontab", 0o600),
    ("etc/cron.d", 0o700),
    ("etc/cron.hourly", 0o700),
    ("etc/cron.daily", 0o700),
    ("etc/cron.weekly", 0o700),
    ("etc/cron.monthly", 0o700),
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
    for &(key, allowed, title) in SYSCTL {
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
    // SSH: more of the effective settings.
    add(
        "SSH",
        "Few sessions per connection",
        "10 or fewer",
        ssh("maxsessions", &|v| {
            v.parse::<u32>().is_ok_and(|n| (1..=10).contains(&n))
        }),
    );
    add(
        "SSH",
        "Logging records who logged in",
        "info or verbose",
        ssh("loglevel", &|v| matches!(v, "info" | "verbose")),
    );
    add(
        "SSH",
        "Remote hosts cannot use forwarded ports",
        "no",
        ssh("gatewayports", &|v| v == "no"),
    );
    add(
        "SSH",
        "No weak ciphers",
        "none of 3des, arcfour, blowfish, cbc",
        ssh("ciphers", &|v| {
            !["3des", "arcfour", "blowfish", "cbc", "rc4"]
                .iter()
                .any(|w| v.contains(w))
        }),
    );
    add(
        "SSH",
        "No weak key exchange",
        "no sha1 groups",
        ssh("kexalgorithms", &|v| {
            !["group1-sha1", "group14-sha1", "exchange-sha1"]
                .iter()
                .any(|w| v.contains(w))
        }),
    );
    add(
        "SSH",
        "Post-quantum key exchange is offered",
        "mlkem or sntrup",
        ssh("kexalgorithms", &|v| {
            v.contains("mlkem") || v.contains("sntrup")
        }),
    );
    // Passwords.
    let days = |key: &'static str, good: &dyn Fn(u32) -> bool| {
        f.login_defs.as_ref().map(|d| {
            let value = d.get(key).cloned().unwrap_or_else(|| "not set".into());
            let ok = value.parse::<u32>().is_ok_and(good);
            (value, ok)
        })
    };
    add(
        "Accounts",
        "Passwords expire",
        "PASS_MAX_DAYS 365 or fewer",
        days("PASS_MAX_DAYS", &|n| (1..=365).contains(&n)),
    );
    add(
        "Accounts",
        "A password is kept for a while before it can change again",
        "PASS_MIN_DAYS 1 or more",
        days("PASS_MIN_DAYS", &|n| n >= 1),
    );
    add(
        "Accounts",
        "People are warned before a password expires",
        "PASS_WARN_AGE 7 or more",
        days("PASS_WARN_AGE", &|n| n >= 7),
    );
    let list = |list: &Option<Vec<String>>| list.as_ref().map(|r| (names(r), r.is_empty()));
    add(
        "Accounts",
        "System accounts cannot log in",
        "none with a shell",
        list(&f.shell_accounts),
    );
    add(
        "Accounts",
        "No two accounts share a user id",
        "none",
        list(&f.duplicate_uids),
    );
    // Mounts.
    let mount = |point: &str, wanted: &[&str]| {
        f.mounts.as_ref().and_then(|m| {
            let options = m.get(point)?;
            let missing: Vec<&str> = wanted
                .iter()
                .copied()
                .filter(|w| !options.iter().any(|o| o == w))
                .collect();
            Some((
                if missing.is_empty() {
                    wanted.join(",")
                } else {
                    format!("missing {}", missing.join(","))
                },
                missing.is_empty(),
            ))
        })
    };
    // A folder that is not a mount of its own cannot be judged here; nothing is reported.
    for (point, wanted) in [
        ("/dev/shm", &["nodev", "nosuid", "noexec"][..]),
        ("/tmp", &["nodev", "nosuid"][..]),
    ] {
        if let Some(found) = mount(point, wanted) {
            add(
                "Files",
                &format!("{point} is mounted with {}", wanted.join(", ")),
                &wanted.join(","),
                Some(found),
            );
        }
    }
    for (module, loadable) in &f.modules {
        add(
            "Kernel",
            &format!("The module {module} is switched off"),
            "not loadable",
            Some((if *loadable { "loadable" } else { "off" }.into(), !loadable)),
        );
    }
    // Services and packages.
    add(
        "System",
        "No old or clear-text services run",
        "none",
        list(&f.legacy_units),
    );
    add(
        "System",
        "No clear-text or legacy packages are installed",
        "none",
        list(&f.legacy_packages),
    );
    for (title, value) in [
        (
            "Ctrl-Alt-Delete does not reboot the server",
            f.ctrl_alt_del_masked,
        ),
        ("System logging is running", f.logging),
        (
            "sudo runs commands in a terminal of their own (use_pty)",
            f.sudo_pty,
        ),
    ] {
        add(
            "System",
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
    let login_defs = read("etc/login.defs").map(|t| {
        t.lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| {
                let mut w = l.split_whitespace();
                Some((w.next()?.to_owned(), w.next()?.to_owned()))
            })
            .collect::<BTreeMap<_, _>>()
    });
    let mounts = read("proc/mounts").map(|t| {
        t.lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                Some((
                    f.get(1)?.to_string(),
                    f.get(3)?.split(',').map(str::to_owned).collect(),
                ))
            })
            .collect::<BTreeMap<_, Vec<String>>>()
    });
    let loaded = read("proc/modules").unwrap_or_default();
    let modules = MODULES
        .iter()
        .map(|m| {
            let live = loaded
                .lines()
                .any(|l| l.split_whitespace().next() == Some(*m));
            let dry = Command::new("modprobe")
                .args(["-n", "-v", m])
                .env("LC_ALL", "C")
                .stdin(Stdio::null())
                .output()
                .ok();
            let loadable = live
                || dry.is_some_and(|o| {
                    let text = String::from_utf8_lossy(&o.stdout);
                    o.status.success()
                        && !text.contains("install /bin/true")
                        && !text.contains("install /bin/false")
                });
            ((*m).to_owned(), loadable)
        })
        .collect();
    let units = output(
        "systemctl",
        &[
            "list-units",
            "--type=service,socket",
            "--state=active",
            "--no-legend",
            "--plain",
        ],
    );
    let legacy_units = units.map(|t| {
        t.lines()
            .filter_map(|l| l.split_whitespace().next())
            .filter(|u| {
                let base = u.split('.').next().unwrap_or_default();
                LEGACY_UNITS.contains(&base)
            })
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });
    let legacy_packages = output("dpkg-query", &["-W", "-f=${Package} ${Status}\\n"]).map(|t| {
        t.lines()
            .filter(|l| l.ends_with("install ok installed"))
            .filter_map(|l| l.split_whitespace().next())
            .filter(|p| LEGACY_PACKAGES.contains(p))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });
    let passwd = read("etc/passwd");
    let shell_accounts = passwd.as_ref().map(|t| {
        field(t.clone(), &|f| {
            let uid = f.get(2).and_then(|u| u.parse::<u32>().ok());
            let shell = f.get(6).copied().unwrap_or_default();
            uid.is_some_and(|u| u != 0 && u < 1000)
                && f[0] != "sync"
                && f[0] != "shutdown"
                && f[0] != "halt"
                && !shell.is_empty()
                && !shell.ends_with("nologin")
                && !shell.ends_with("/false")
        })
    });
    let duplicate_uids = passwd.as_ref().map(|t| {
        let mut seen = BTreeMap::<&str, usize>::new();
        for l in t.lines() {
            if let Some(uid) = l.split(':').nth(2) {
                *seen.entry(uid).or_default() += 1;
            }
        }
        seen.into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(u, _)| u.to_owned())
            .collect()
    });
    let ctrl_alt_del_masked =
        output("systemctl", &["is-enabled", "ctrl-alt-del.target"]).map(|t| t.trim() == "masked");
    let logging = any_active(&["systemd-journald", "rsyslog", "syslog-ng"]);
    let sudo_pty = {
        let mut text = read("etc/sudoers");
        if let Ok(dir) = std::fs::read_dir(root.join("etc/sudoers.d")) {
            for e in dir.flatten() {
                if let Ok(more) = std::fs::read_to_string(e.path()) {
                    text.get_or_insert_with(String::new).push_str(&more);
                }
            }
        }
        text.map(|t| {
            t.lines().any(|l| {
                let l = l.trim();
                l.starts_with("Defaults") && l.contains("use_pty") && !l.contains("!use_pty")
            })
        })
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
        login_defs,
        mounts,
        modules,
        legacy_units,
        legacy_packages,
        shell_accounts,
        duplicate_uids,
        ctrl_alt_del_masked,
        logging,
        sudo_pty,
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

    #[test]
    fn the_wider_checks_judge_what_they_were_given() {
        let facts = Facts {
            login_defs: Some(BTreeMap::from([
                ("PASS_MAX_DAYS".to_owned(), "99999".to_owned()),
                ("PASS_WARN_AGE".to_owned(), "7".to_owned()),
            ])),
            mounts: Some(BTreeMap::from([(
                "/dev/shm".to_owned(),
                vec!["rw".into(), "nodev".into(), "nosuid".into()],
            )])),
            modules: vec![("cramfs".into(), true), ("udf".into(), false)],
            legacy_packages: Some(vec!["telnet".into()]),
            shell_accounts: Some(vec![]),
            sshd: Some(BTreeMap::from([
                ("ciphers".to_owned(), "aes256-ctr,3des-cbc".to_owned()),
                (
                    "kexalgorithms".to_owned(),
                    "mlkem768x25519-sha256".to_owned(),
                ),
            ])),
            ..Default::default()
        };
        let r = evaluate(&facts);
        let status = |title: &str| {
            r.checks
                .iter()
                .find(|c| c.title.contains(title))
                .map(|c| c.status)
        };
        assert_eq!(status("Passwords expire"), Some(Status::Fail));
        assert_eq!(status("People are warned"), Some(Status::Pass));
        assert_eq!(status("/dev/shm"), Some(Status::Fail));
        assert_eq!(status("/tmp is mounted"), None);
        assert_eq!(status("module cramfs"), Some(Status::Fail));
        assert_eq!(status("module udf"), Some(Status::Pass));
        assert_eq!(status("clear-text or legacy packages"), Some(Status::Fail));
        assert_eq!(status("System accounts cannot"), Some(Status::Pass));
        assert_eq!(status("weak ciphers"), Some(Status::Fail));
        assert_eq!(status("Post-quantum"), Some(Status::Pass));
        assert!(r.checks.len() >= 60);
    }
}
