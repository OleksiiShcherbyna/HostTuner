//! Alerts: a light check every few minutes by a systemd timer, and a message when something new
//! goes wrong (or comes back to normal). It reads only.
use crate::monitor::{self, Notify};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const NOTIFY: &str = "/etc/hosttuner/notify.toml";
const RULES: &str = "/etc/hosttuner/alerts.toml";
const STATE: &str = "/var/lib/hosttuner/alerts.json";
const EVENTS: &str = "/var/lib/hosttuner/events.log";
/// Events are kept for eight days, like the history.
const EVENT_KEEP: u64 = 8 * 24 * 3600;
const SERVICE: &str = "/etc/systemd/system/tunewright-alerts.service";
const TIMER: &str = "/etc/systemd/system/tunewright-alerts.timer";

/// What to watch. A zero switches that check off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub disk_percent: u8,
    pub memory_percent: u8,
    pub services: bool,
    pub certificate_days: u16,
    /// The newest backup archive is older than this many days (only where backups are set up).
    pub backup_days: u16,
    /// Quiet hours (local time, 0-23): nothing is sent from `quiet_from` until `quiet_to`; what
    /// is found is held and told afterwards. Equal numbers switch it off.
    pub quiet_from: u8,
    pub quiet_to: u8,
    pub ssh_logins: bool,
    /// A new user, a new SSH key or a new listening port.
    pub changes: bool,
    /// A disk that says it is failing, or counts sectors it cannot read.
    pub smart: bool,
    pub minutes: u16,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            disk_percent: 90,
            memory_percent: 95,
            services: true,
            certificate_days: 14,
            backup_days: 3,
            quiet_from: 0,
            quiet_to: 0,
            ssh_logins: true,
            changes: true,
            smart: true,
            minutes: 5,
        }
    }
}

impl Rules {
    fn check(&self) -> Result<()> {
        anyhow::ensure!(
            self.disk_percent <= 100 && self.memory_percent <= 100,
            "A share is a number from 0 to 100"
        );
        anyhow::ensure!(
            (1..=1440).contains(&self.minutes),
            "Check every 1 to 1440 minutes"
        );
        anyhow::ensure!(
            self.quiet_from < 24 && self.quiet_to < 24,
            "Quiet hours are hours from 0 to 23"
        );
        Ok(())
    }
}

/// Whether `hour` falls in the quiet hours; a range may wrap past midnight (22 to 7).
fn is_quiet(rules: &Rules, hour: u8) -> bool {
    let (from, to) = (rules.quiet_from, rules.quiet_to);
    match from.cmp(&to) {
        std::cmp::Ordering::Equal => false,
        std::cmp::Ordering::Less => (from..to).contains(&hour),
        std::cmp::Ordering::Greater => hour >= from || hour < to,
    }
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub on: bool,
    pub telegram: bool,
    pub webhook: bool,
    pub ntfy: bool,
    pub chat: String,
    pub email: String,
    #[serde(flatten)]
    pub rules: Rules,
}

fn rules() -> Rules {
    fs::read_to_string(RULES)
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn status() -> Status {
    let notify = monitor::load_notify().unwrap_or_default();
    Status {
        on: Path::new(TIMER).exists(),
        telegram: !notify.telegram_token.is_empty() && !notify.telegram_chat.is_empty(),
        webhook: !notify.webhook.is_empty(),
        ntfy: !notify.ntfy.is_empty(),
        chat: notify.telegram_chat,
        email: notify.email,
        rules: rules(),
    }
}

/// Readable and writable by root only, from the first byte.
fn write_secret(path: &str, text: &str) -> Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let path = Path::new(path);
    fs::create_dir_all(path.parent().context("no folder")?)?;
    let next = path.with_extension("new");
    let _ = fs::remove_file(&next);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&next)?
        .write_all(text.as_bytes())?;
    fs::rename(&next, path)?;
    Ok(())
}

fn systemctl(args: &[&str]) -> Result<()> {
    let status = Command::new("systemctl").args(args).status()?;
    anyhow::ensure!(status.success(), "systemctl {} failed", args.join(" "));
    Ok(())
}

/// `mail` is whether a message may go by e-mail: the mail program needs more than the strict
/// sandbox allows.
fn units(binary: &str, minutes: u16, mail: bool) -> (String, String) {
    let harden = if mail {
        monitor::HARDEN_LIGHT.to_owned()
    } else {
        format!("{}{}", monitor::HARDEN_LIGHT, monitor::HARDEN_STRICT)
    };
    (
        format!(
            "[Unit]\nDescription=HostTuner alerts (read-only check)\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=oneshot\nExecStart={binary} alerts watch\nNice=10\n{harden}"
        ),
        format!(
            "[Unit]\nDescription=HostTuner alerts every {minutes} minutes\n\n[Timer]\nOnBootSec=2min\nOnUnitActiveSec={minutes}min\n\n[Install]\nWantedBy=timers.target\n"
        ),
    )
}

/// Saves where to write and what to watch, and starts the timer.
pub fn set(json: &str) -> Result<String> {
    let request: serde_json::Value =
        serde_json::from_str(json).context("unreadable alert settings")?;
    let text = |key: &str| request[key].as_str().unwrap_or_default().trim().to_owned();
    let old = monitor::load_notify().unwrap_or_default();
    let mut notify = Notify {
        telegram_token: text("telegram_token"),
        telegram_chat: text("telegram_chat"),
        email: text("email"),
        webhook: text("webhook"),
        ntfy: text("ntfy"),
    };
    // An address that is a secret is kept when the box is left empty.
    if notify.webhook.is_empty() {
        notify.webhook = old.webhook.clone();
    }
    if notify.ntfy.is_empty() {
        notify.ntfy = old.ntfy.clone();
    }
    if notify.telegram_token.is_empty() {
        notify.telegram_token = old.telegram_token;
    }
    anyhow::ensure!(
        !notify.is_empty(),
        "Give a Telegram bot token and chat, or an e-mail address"
    );
    let file = format!(
        "telegram_token = {}\ntelegram_chat = {}\nemail = {}\nwebhook = {}\nntfy = {}\n",
        toml::Value::from(notify.telegram_token.clone()),
        toml::Value::from(notify.telegram_chat.clone()),
        toml::Value::from(notify.email.clone()),
        toml::Value::from(notify.webhook.clone()),
        toml::Value::from(notify.ntfy.clone()),
    );
    // The same checks as for a file written by hand.
    Notify::parse(&file)?;
    let number = |key: &str, usual: u16| {
        request[key]
            .as_u64()
            .or_else(|| request[key].as_str().and_then(|s| s.trim().parse().ok()))
            .map_or(Ok(usual), u16::try_from)
    };
    let default = Rules::default();
    let rules = Rules {
        disk_percent: number("disk_percent", default.disk_percent.into())?.try_into()?,
        memory_percent: number("memory_percent", default.memory_percent.into())?.try_into()?,
        services: request["services"].as_bool().unwrap_or(true),
        certificate_days: number("certificate_days", default.certificate_days)?,
        backup_days: number("backup_days", default.backup_days)?,
        quiet_from: number("quiet_from", 0)?.try_into()?,
        quiet_to: number("quiet_to", 0)?.try_into()?,
        ssh_logins: request["ssh_logins"].as_bool().unwrap_or(true),
        changes: request["changes"].as_bool().unwrap_or(true),
        smart: request["smart"].as_bool().unwrap_or(true),
        minutes: number("minutes", default.minutes)?,
    };
    rules.check()?;
    let binary = std::env::current_exe()?;
    // The window runs a copy of its own; the timer needs one that stays.
    let installed = Path::new("/usr/local/bin/ht");
    if binary != installed {
        let next = installed.with_extension("new");
        let _ = fs::remove_file(&next);
        fs::copy(&binary, &next)?;
        fs::rename(&next, installed)?;
    }
    monitor::only_root_can_change(installed)?;
    write_secret(NOTIFY, &file)?;
    write_secret(RULES, &toml::to_string(&rules)?)?;
    fs::create_dir_all("/var/lib/hosttuner")?;
    let (service, timer) = units("/usr/local/bin/ht", rules.minutes, !notify.email.is_empty());
    fs::write(SERVICE, service)?;
    fs::write(TIMER, timer)?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "tunewright-alerts.timer"])?;
    systemctl(&["restart", "tunewright-alerts.timer"])?;
    Ok(format!(
        "Alerts are on: the server is checked every {} minutes.",
        rules.minutes
    ))
}

pub fn off() -> Result<String> {
    if !Path::new(TIMER).exists() {
        return Ok("Alerts were already off.".into());
    }
    systemctl(&["disable", "--now", "tunewright-alerts.timer"])?;
    fs::remove_file(SERVICE)?;
    fs::remove_file(TIMER)?;
    systemctl(&["daemon-reload"])?;
    Ok("Alerts are off. The address and the token are kept.".into())
}

fn host() -> String {
    fs::read_to_string("/etc/hostname")
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub fn test() -> Result<String> {
    let to = monitor::load_notify()?;
    let sent = monitor::send(&to, &format!("HostTuner: a test message from {}", host()))?;
    Ok(format!("Sent by {}.", sent.join(" and ")))
}

/// Mount points at or over the limit, from `df -P`.
fn full_disks(df: &str, limit: u8) -> Vec<(String, u8)> {
    df.lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let used: u8 = fields.get(4)?.trim_end_matches('%').parse().ok()?;
            let mount = fields.get(5..)?.join(" ");
            (limit > 0 && used >= limit && !mount.is_empty()).then_some((mount, used))
        })
        .collect()
}

fn memory_share(meminfo: &str) -> Option<u8> {
    let value = |name: &str| -> Option<u64> {
        meminfo
            .lines()
            .find(|l| l.starts_with(name))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    };
    let (total, free) = (value("MemTotal:")?, value("MemAvailable:")?);
    u8::try_from((total.checked_sub(free)? * 100).checked_div(total)?).ok()
}

fn output(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// What is wrong now: a key that stays the same while it lasts, and what to say.
fn troubles(rules: &Rules) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let df = output(
        "df",
        &[
            "-P", "-x", "tmpfs", "-x", "devtmpfs", "-x", "squashfs", "-x", "overlay",
        ],
    );
    for (mount, used) in full_disks(&df, rules.disk_percent) {
        found.insert(
            format!("disk {mount}"),
            format!("Disk {mount} is {used}% full"),
        );
    }
    let memory = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    if let Some(used) = memory_share(&memory)
        && rules.memory_percent > 0
        && used >= rules.memory_percent
    {
        found.insert("memory".into(), format!("Memory is {used}% used"));
    }
    if rules.services {
        let failed = output("systemctl", &["--failed", "--plain", "--no-legend"]);
        for name in failed.lines().filter_map(|l| l.split_whitespace().next()) {
            found.insert(
                format!("service {name}"),
                format!("Service {name} has failed"),
            );
        }
    }
    if rules.smart {
        for disk in crate::smart::report().disks {
            if !disk.warnings.is_empty() || disk.passed == Some(false) {
                found.insert(
                    format!("disk health {}", disk.device),
                    format!(
                        "Disk {} ({}): {}",
                        disk.device,
                        disk.model,
                        disk.warnings.join("; ")
                    ),
                );
            }
        }
    }
    if rules.certificate_days > 0 {
        for cert in crate::certs::scan(Path::new("/")) {
            if cert.days_left <= i64::from(rules.certificate_days) {
                found.insert(
                    format!("certificate {}", cert.name),
                    format!("Certificate {} ends in {} days", cert.name, cert.days_left),
                );
            }
        }
    }
    if rules.backup_days > 0 {
        let status = crate::backup::status();
        if status.timer_active {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            if let Some(text) = stale_backup(
                status.archives.first().map(|a| a.time),
                now,
                rules.backup_days,
            ) {
                found.insert("backup".into(), text);
            }
        }
    }
    found
}

/// What to say when the newest archive is older than `days` (or there is none): `None` if it is
/// recent enough.
fn stale_backup(newest: Option<u64>, now: u64, days: u16) -> Option<String> {
    match newest {
        None => Some("Backups are set up but there is no archive yet".into()),
        Some(time) => {
            let age = now.saturating_sub(time) / 86_400;
            (age >= u64::from(days)).then(|| format!("The newest backup is {age} days old"))
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Seen {
    active: Vec<String>,
    since: u64,
    /// Users, keys and ports as they were at the last round; empty before the first.
    #[serde(default)]
    known: Vec<String>,
}

/// Who may log in and what listens, one line each: `user root`, `key alice AAAA… comment`,
/// `port 0.0.0.0:22`. Compared round to round, a new line is news.
fn footprint(passwd: &str, keys: &[(String, String)], ss: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in passwd.lines() {
        let f: Vec<&str> = line.split(':').collect();
        let uid: u32 = f.get(2).and_then(|u| u.parse().ok()).unwrap_or(u32::MAX);
        let shell = f.get(6).copied().unwrap_or("");
        let login = !(shell.ends_with("nologin") || shell.ends_with("false"));
        if let Some(name) = f.first()
            && (uid == 0 || ((1000..65000).contains(&uid) && login))
        {
            out.push(format!("user {name}"));
        }
    }
    for (user, text) in keys {
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            // The key itself is the second word of the line; options may stand before it.
            let words: Vec<&str> = line.split_whitespace().collect();
            let at = words
                .iter()
                .position(|w| {
                    w.starts_with("ssh-") || w.starts_with("ecdsa-") || w.starts_with("sk-")
                })
                .unwrap_or(0);
            let blob = words.get(at + 1).copied().unwrap_or("");
            let comment = words.get(at + 2..).map(|c| c.join(" ")).unwrap_or_default();
            let short: String = blob
                .chars()
                .rev()
                .take(16)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            out.push(
                format!("key {user} …{short} {comment}")
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    for line in ss.lines() {
        // `LISTEN 0 4096 0.0.0.0:22 0.0.0.0:*`: the fourth column is the local address.
        if let Some(addr) = line.split_whitespace().nth(3)
            && addr.contains(':')
        {
            out.push(format!("port {addr}"));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// What is new since the last round, in words. Nothing the first time: that is the baseline.
fn changes(before: &[String], now: &[String]) -> Vec<String> {
    if before.is_empty() {
        return Vec::new();
    }
    now.iter()
        .filter(|l| !before.contains(l))
        .map(|l| match l.split_once(' ') {
            Some(("user", name)) => format!("New user: {name}"),
            Some(("key", rest)) => format!("New SSH key: {rest}"),
            Some(("port", addr)) => format!("New listening port: {addr}"),
            _ => l.clone(),
        })
        .collect()
}

pub(crate) fn read_footprint() -> Vec<String> {
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let mut keys = Vec::new();
    for line in passwd.lines() {
        let f: Vec<&str> = line.split(':').collect();
        if let (Some(user), Some(home)) = (f.first(), f.get(5))
            && let Ok(text) = fs::read_to_string(Path::new(home).join(".ssh/authorized_keys"))
        {
            keys.push(((*user).to_owned(), text));
        }
    }
    footprint(&passwd, &keys, &output("ss", &["-tuln", "-H"]))
}

/// The lines to send: what is new, then what is over.
fn news(before: &[String], now: &BTreeMap<String, String>) -> Vec<String> {
    let new = now
        .iter()
        .filter(|(key, _)| !before.contains(key))
        .map(|(_, text)| format!("PROBLEM: {text}"));
    let over = before
        .iter()
        .filter(|key| !now.contains_key(*key))
        .map(|key| format!("Back to normal: {key}"));
    new.chain(over).collect()
}

/// What happened in the last `hours` hours: `(time, text)`, the oldest first.
pub fn events(hours: u64) -> Vec<(u64, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    parse_events(
        &fs::read_to_string(EVENTS).unwrap_or_default(),
        now.saturating_sub(hours.clamp(1, 192) * 3600),
    )
}

fn parse_events(text: &str, from: u64) -> Vec<(u64, String)> {
    text.lines()
        .filter_map(|l| {
            let (t, rest) = l.split_once('\t')?;
            Some((t.parse::<u64>().ok()?, rest.to_owned()))
        })
        .filter(|(t, _)| *t >= from)
        .collect()
}

/// Adds the lines to the log, one per line, and drops what is older than eight days.
fn note_events(lines: &[String], time: u64) {
    let mut all = parse_events(
        &fs::read_to_string(EVENTS).unwrap_or_default(),
        time.saturating_sub(EVENT_KEEP),
    );
    all.extend(lines.iter().map(|l| (time, l.replace(['\n', '\t'], " "))));
    let keep = all.len().saturating_sub(500);
    let text: String = all[keep..]
        .iter()
        .map(|(t, l)| format!("{t}\t{l}\n"))
        .collect();
    let _ = fs::write(EVENTS, text);
}

/// One round of the timer. What could not be sent is tried again next time.
pub fn watch() -> Result<String> {
    let rules = rules();
    let seen: Seen = fs::read(STATE)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let now = troubles(&rules);
    let mut lines = news(&seen.active, &now);
    if rules.ssh_logins && seen.since > 0 {
        let since = format!("@{}", seen.since);
        let log = output(
            "journalctl",
            &[
                "-t",
                "sshd",
                "-t",
                "sshd-session",
                "--since",
                &since,
                "-o",
                "cat",
                "--no-pager",
            ],
        );
        lines.extend(
            log.lines()
                .filter(|l| l.starts_with("Accepted "))
                .take(10)
                .map(|l| format!("SSH login: {l}")),
        );
    }
    let known = if rules.changes {
        read_footprint()
    } else {
        Vec::new()
    };
    lines.extend(changes(&seen.known, &known));
    let hour: u8 = output("date", &["+%H"]).trim().parse().unwrap_or(12);
    if !lines.is_empty() && is_quiet(&rules, hour) {
        // Held: the state is not moved, so the same news comes again after the quiet hours.
        return Ok("Quiet hours: held.".into());
    }
    if !lines.is_empty() {
        let to = monitor::load_notify()?;
        monitor::send(&to, &format!("HostTuner, {}\n{}", host(), lines.join("\n")))?;
    }
    let state = Seen {
        active: now.keys().cloned().collect(),
        since: time,
        known,
    };
    write_secret(STATE, &serde_json::to_string(&state)?)?;
    note_events(&lines, time);
    Ok(if lines.is_empty() {
        "Nothing new.".into()
    } else {
        lines.join("\n")
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn quiet_hours_can_wrap_past_midnight_and_equal_hours_mean_never() {
        let mut r = super::Rules::default();
        assert!(!super::is_quiet(&r, 3));
        (r.quiet_from, r.quiet_to) = (22, 7);
        assert!(super::is_quiet(&r, 23) && super::is_quiet(&r, 3) && !super::is_quiet(&r, 7));
        assert!(!super::is_quiet(&r, 12));
        (r.quiet_from, r.quiet_to) = (1, 5);
        assert!(super::is_quiet(&r, 1) && !super::is_quiet(&r, 5) && !super::is_quiet(&r, 0));
    }

    #[test]
    fn an_old_or_missing_backup_is_news_and_a_fresh_one_is_not() {
        let day = 86_400;
        assert!(super::stale_backup(Some(100 * day), 101 * day, 3).is_none());
        assert_eq!(
            super::stale_backup(Some(100 * day), 104 * day, 3).as_deref(),
            Some("The newest backup is 4 days old")
        );
        assert!(super::stale_backup(None, 5, 3).is_some());
    }

    #[test]
    fn events_are_read_back_by_age_and_bad_lines_are_skipped() {
        let text = "100\tPROBLEM: disk\nnonsense\n200\tBack to normal: disk\nx\ty\n";
        assert_eq!(super::parse_events(text, 0).len(), 2);
        let late = super::parse_events(text, 150);
        assert_eq!(late, vec![(200, "Back to normal: disk".to_owned())]);
    }

    #[test]
    fn the_timer_service_is_sandboxed_and_mail_gets_the_looser_sandbox() {
        let (strict, _) = super::units("/usr/local/bin/ht", 5, false);
        assert!(strict.contains("ProtectSystem=strict"));
        assert!(strict.contains("NoNewPrivileges=yes"));
        assert!(strict.contains("ReadWritePaths=-/var/lib/hosttuner"));
        let (mail, _) = super::units("/usr/local/bin/ht", 5, true);
        assert!(mail.contains("ProtectKernelTunables=yes"));
        assert!(!mail.contains("ProtectSystem") && !mail.contains("NoNewPrivileges"));
    }

    use super::*;

    #[test]
    fn only_news_is_sent() {
        let now: BTreeMap<String, String> =
            [("memory".to_owned(), "Memory is 99% used".to_owned())]
                .into_iter()
                .collect();
        assert_eq!(news(&[], &now), ["PROBLEM: Memory is 99% used"]);
        assert!(news(&["memory".to_owned()], &now).is_empty());
        assert_eq!(
            news(&["disk /".to_owned(), "memory".to_owned()], &now),
            ["Back to normal: disk /"]
        );
    }

    #[test]
    fn new_users_keys_and_ports_are_news() {
        let passwd = "root:x:0:0::/root:/bin/bash\ndaemon:x:1:1::/:/usr/sbin/nologin\nalice:x:1000:1000::/home/alice:/bin/bash\n";
        let keys = vec![(
            "alice".to_owned(),
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIabcdefghijklmnop alice@laptop\n".to_owned(),
        )];
        let ss = "LISTEN 0 128 0.0.0.0:22 0.0.0.0:*\nLISTEN 0 128 [::]:22 [::]:*\n";
        let before = footprint(passwd, &keys, ss);
        assert!(before.contains(&"user alice".to_owned()));
        assert!(!before.iter().any(|l| l.contains("daemon")));
        assert!(before.contains(&"port 0.0.0.0:22".to_owned()));
        // The first round is a baseline.
        assert!(changes(&[], &before).is_empty());
        let after = footprint(
            &format!("{passwd}mallory:x:1001:1001::/home/m:/bin/bash\n"),
            &keys,
            &format!("{ss}LISTEN 0 1 0.0.0.0:4444 0.0.0.0:*\n"),
        );
        let news = changes(&before, &after);
        assert_eq!(
            news,
            ["New listening port: 0.0.0.0:4444", "New user: mallory"]
        );
        assert!(changes(&after, &after).is_empty());
    }

    #[test]
    fn disks_and_memory_are_read() {
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                  /dev/vda1 100 95 5 95% /\n/dev/vdb 100 10 90 10% /data\n";
        assert_eq!(full_disks(df, 90), [("/".to_owned(), 95)]);
        assert!(full_disks(df, 0).is_empty());
        assert_eq!(
            memory_share("MemTotal: 1000 kB\nMemFree: 10 kB\nMemAvailable: 250 kB\n"),
            Some(75)
        );
    }
}
