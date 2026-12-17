//! What runs by itself on the server: systemd timers and cron jobs. A timer can be run at once,
//! switched off or on; a cron job can be added here and the ones added here removed.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, process::Command};

const CRON_D: &str = "/etc/cron.d";
/// Files written here start with this name, and only those are removed here.
const PREFIX: &str = "tunewright-";
const MARK: &str = "# Written by HostTuner.";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Timer {
    pub unit: String,
    /// The service it starts.
    pub activates: String,
    pub enabled: bool,
    pub next: String,
    pub last: String,
    /// Part of HostTuner itself: left alone.
    pub kept: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Job {
    pub schedule: String,
    pub user: String,
    pub command: String,
    /// Where it is written: a file, or the user's own crontab.
    pub source: String,
    /// Made here, so it can be removed here.
    pub own: bool,
    /// The name it was given here.
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub timers: Vec<Timer>,
    pub jobs: Vec<Job>,
    pub cron: bool,
}

#[derive(Debug, Deserialize)]
struct NewJob {
    name: String,
    schedule: String,
    #[serde(default)]
    user: String,
    command: String,
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .with_context(|| format!("{program} is not installed"))?;
    ensure!(
        out.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `Key=value` lines of `systemctl show`.
fn property<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines()
        .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
        .unwrap_or_default()
        .trim()
}

fn timers() -> Vec<Timer> {
    let Ok(files) = run(
        "systemctl",
        &[
            "list-unit-files",
            "--type=timer",
            "--no-legend",
            "--no-pager",
        ],
    ) else {
        return Vec::new();
    };
    let units: Vec<&str> = files
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (unit, state) = (fields.next()?, fields.next()?);
            (unit.ends_with(".timer") && matches!(state, "enabled" | "disabled" | "static"))
                .then_some(unit)
        })
        .collect();
    // One call for all of them: a block of properties per unit, in the order asked.
    let mut args = vec![
        "show",
        "-p",
        "Id,Unit,NextElapseUSecRealtime,LastTriggerUSec,ActiveState",
    ];
    args.extend(&units);
    let shown = run("systemctl", &args).unwrap_or_default();
    let mut found = Vec::new();
    for block in shown.split("\n\n").filter(|b| !b.trim().is_empty()) {
        let unit = property(block, "Id");
        if unit.is_empty() {
            continue;
        }
        let active = property(block, "ActiveState") == "active";
        found.push(Timer {
            unit: unit.to_owned(),
            activates: property(block, "Unit").to_owned(),
            enabled: active,
            next: if active {
                property(block, "NextElapseUSecRealtime").to_owned()
            } else {
                String::new()
            },
            last: property(block, "LastTriggerUSec").to_owned(),
            kept: unit.starts_with("tunewright"),
        });
    }
    // Running ones first, then by the next start.
    found.sort_by(|a, b| {
        (!a.enabled, a.next.is_empty(), &a.unit).cmp(&(!b.enabled, b.next.is_empty(), &b.unit))
    });
    found
}

/// One line of a crontab; `system` tables have the user as the sixth field.
fn parse_line(line: &str, system: bool, source: &str, own: bool, name: &str) -> Option<Job> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    // `NAME=value` lines set the environment of the table.
    if line
        .split_whitespace()
        .next()
        .is_some_and(|w| w.contains('=') && !w.starts_with('@') && !w.starts_with('*'))
    {
        return None;
    }
    let mut parts = line.split_whitespace();
    let first = parts.next()?;
    let schedule = if first.starts_with('@') {
        first.to_owned()
    } else {
        std::iter::once(first)
            .chain(parts.by_ref().take(4))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let user = if system {
        parts.next()?.to_owned()
    } else {
        String::new()
    };
    let command = parts.collect::<Vec<_>>().join(" ");
    if command.is_empty() {
        return None;
    }
    Some(Job {
        schedule,
        user,
        command,
        source: source.to_owned(),
        own,
        name: name.to_owned(),
    })
}

fn jobs() -> Vec<Job> {
    let mut found = Vec::new();
    if let Ok(text) = fs::read_to_string("/etc/crontab") {
        found.extend(
            text.lines()
                .filter_map(|l| parse_line(l, true, "/etc/crontab", false, "")),
        );
    }
    if let Ok(entries) = fs::read_dir(CRON_D) {
        let mut files: Vec<_> = entries.flatten().collect();
        files.sort_by_key(std::fs::DirEntry::file_name);
        for entry in files {
            let file = entry.file_name().to_string_lossy().into_owned();
            let Ok(text) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let own = file.starts_with(PREFIX) && text.starts_with(MARK);
            let name = if own {
                file.trim_start_matches(PREFIX).to_owned()
            } else {
                String::new()
            };
            let source = format!("{CRON_D}/{file}");
            found.extend(
                text.lines()
                    .filter_map(|l| parse_line(l, true, &source, own, &name)),
            );
        }
    }
    for dir in ["/var/spool/cron/crontabs", "/var/spool/cron"] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let user = entry.file_name().to_string_lossy().into_owned();
            let Ok(text) = fs::read_to_string(entry.path()) else {
                continue;
            };
            found.extend(text.lines().filter_map(|l| {
                parse_line(l, false, &format!("crontab of {user}"), false, "").map(|mut j| {
                    j.user.clone_from(&user);
                    j
                })
            }));
        }
    }
    found
}

pub fn report() -> Report {
    Report {
        timers: timers(),
        jobs: jobs(),
        cron: Path::new(CRON_D).is_dir() || Path::new("/etc/crontab").exists(),
    }
}

fn valid_unit(unit: &str) -> bool {
    unit.len() <= 128
        && unit.ends_with(".timer")
        && !unit.starts_with('-')
        && unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.@:\\".contains(c))
}

/// Starts the service of a timer now, without waiting for it to finish.
pub fn run_now(unit: &str) -> Result<String> {
    ensure!(valid_unit(unit), "That is not the name of a timer");
    let shown = run("systemctl", &["show", unit, "-p", "Unit"])?;
    let service = property(&shown, "Unit").to_owned();
    ensure!(
        !service.is_empty() && !service.starts_with('-'),
        "{unit} has no service to start"
    );
    run("systemctl", &["start", "--no-block", &service])?;
    Ok(format!(
        "Started {service}. Its result is in the journal of that service."
    ))
}

/// Switches a timer off (and stops it) or on again.
pub fn switch(unit: &str, on: bool) -> Result<String> {
    ensure!(valid_unit(unit), "That is not the name of a timer");
    ensure!(
        !unit.starts_with("tunewright"),
        "{unit} belongs to HostTuner itself and is not switched here"
    );
    let verb = if on { "enable" } else { "disable" };
    run("systemctl", &[verb, "--now", unit])?;
    Ok(format!(
        "{unit} is {}.",
        if on { "on again" } else { "switched off" }
    ))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_schedule(schedule: &str) -> bool {
    const SHORT: [&str; 7] = [
        "@hourly",
        "@daily",
        "@weekly",
        "@monthly",
        "@yearly",
        "@annually",
        "@reboot",
    ];
    if SHORT.contains(&schedule) {
        return true;
    }
    let fields: Vec<&str> = schedule.split_whitespace().collect();
    fields.len() == 5
        && fields.iter().all(|f| {
            !f.is_empty()
                && f.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "*/,-".contains(c))
        })
}

/// `{"name":…,"schedule":"30 3 * * *","user":"root","command":…}`: written as `/etc/cron.d/tunewright-name`.
pub fn add(json: &str) -> Result<String> {
    let job: NewJob = serde_json::from_str(json.trim()).context("The job could not be read")?;
    ensure!(
        valid_name(&job.name),
        "The name is letters, digits, - and _ only"
    );
    ensure!(
        valid_schedule(job.schedule.trim()),
        "The schedule is five fields such as `30 3 * * *`, or @daily, @weekly"
    );
    let user = if job.user.trim().is_empty() {
        "root"
    } else {
        job.user.trim()
    };
    ensure!(
        user.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            && !user.starts_with('-'),
        "That is not a user name"
    );
    let command = job.command.trim();
    ensure!(!command.is_empty(), "Write the command to run");
    if command.chars().any(char::is_control) || command.len() > 1000 {
        bail!("The command must be one line");
    }
    let path = format!("{CRON_D}/{PREFIX}{}", job.name);
    ensure!(
        !Path::new(&path).exists(),
        "A job with this name is already here"
    );
    fs::create_dir_all(CRON_D)?;
    let text = format!(
        "{MARK}\nSHELL=/bin/sh\nPATH=/usr/local/sbin:/usr/local/bin:/sbin:/bin:/usr/sbin:/usr/bin\n{} {user} {command}\n",
        job.schedule.trim()
    );
    fs::write(&path, text)?;
    // cron ignores files that others can write.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    }
    Ok(format!(
        "Added the job {} ({}). Cron reads it by itself within a minute.",
        job.name,
        job.schedule.trim()
    ))
}

/// Removes a job made here.
pub fn remove(name: &str) -> Result<String> {
    ensure!(valid_name(name), "That is not the name of a job");
    let path = format!("{CRON_D}/{PREFIX}{name}");
    let text = fs::read_to_string(&path).context("There is no such job made here")?;
    ensure!(
        text.starts_with(MARK),
        "That file was not written by HostTuner"
    );
    fs::remove_file(&path)?;
    Ok(format!("Removed the job {name}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_lines_are_read() {
        let job = parse_line(
            "17 *\t* * *\troot    cd / && run-parts /etc/cron.hourly",
            true,
            "/etc/crontab",
            false,
            "",
        )
        .unwrap();
        assert_eq!(job.schedule, "17 * * * *");
        assert_eq!(job.user, "root");
        assert_eq!(job.command, "cd / && run-parts /etc/cron.hourly");

        let job = parse_line("@daily /usr/bin/backup now", false, "x", false, "").unwrap();
        assert_eq!(
            (job.schedule.as_str(), job.command.as_str()),
            ("@daily", "/usr/bin/backup now")
        );
        assert!(parse_line("SHELL=/bin/sh", true, "x", false, "").is_none());
        assert!(parse_line("# 1 2 3 4 5 root x", true, "x", false, "").is_none());
        assert!(parse_line("MAILTO=a@b.c", false, "x", false, "").is_none());
    }

    #[test]
    fn schedules_and_names_are_checked() {
        assert!(valid_schedule("30 3 * * *"));
        assert!(valid_schedule("*/5 0-6 1,15 * mon"));
        assert!(valid_schedule("@weekly"));
        assert!(!valid_schedule("30 3 * *"));
        assert!(!valid_schedule("30 3 * * * ; rm -rf /"));
        assert!(!valid_schedule("@never"));
        assert!(valid_name("nightly-dump"));
        assert!(!valid_name("../x"));
        assert!(valid_unit("apt-daily.timer"));
        assert!(!valid_unit("-x.timer"));
        assert!(!valid_unit("a b.timer"));
    }

    #[test]
    fn a_job_needs_a_name_a_schedule_and_one_line() {
        assert!(add(r#"{"name":"a b","schedule":"@daily","command":"true"}"#).is_err());
        assert!(add(r#"{"name":"ab","schedule":"daily","command":"true"}"#).is_err());
        assert!(add(r#"{"name":"ab","schedule":"@daily","command":"a\nb"}"#).is_err());
        assert!(add(r#"{"name":"ab","schedule":"@daily","user":"-x","command":"true"}"#).is_err());
        assert!(add(r#"{"name":"ab","schedule":"@daily","command":""}"#).is_err());
    }
}

#[cfg(test)]
mod machine_tests {
    #[test]
    fn this_machine_can_be_listed() {
        let report = super::report();
        // On a server with systemd there are timers; elsewhere the list is empty, not an error.
        assert!(report.timers.iter().all(|t| t.unit.ends_with(".timer")));
    }
}
