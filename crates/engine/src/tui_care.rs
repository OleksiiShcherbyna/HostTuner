//! The rows of the maintenance screens (cleanup, baseline, CVE, what has failed, log rotation,
//! backups, the folder tree) and what each confirmed word does.
use crate::{
    accounts, backup, cisfix, cleanup, compliance, cve, disktree, health, logrotate, ops, schedule,
    services,
    tui_tools::{Item, Tool},
};
use std::path::Path;

pub type Job = Box<dyn FnOnce() -> anyhow::Result<String> + Send>;

fn row(label: String, detail: String, key: String) -> Item {
    Item {
        label,
        detail,
        key,
        action: None,
        more: Vec::new(),
    }
}

fn can(mut item: Item, word: &'static str, question: String) -> Item {
    item.action = Some((word, question));
    item
}

fn cleanups() -> Vec<Item> {
    cleanup::scan()
        .into_iter()
        .map(|c| {
            let size = cleanup::human(c.bytes);
            let care = if c.careful {
                "\n\nCheck first: this removes something you may still want."
            } else {
                ""
            };
            let item = row(
                format!("{size:>9}  {}", c.id),
                format!(
                    "{}: {size}{care}\n\n{}\n\nPress Enter to clean it.",
                    c.id,
                    c.items.join("\n")
                ),
                c.id.clone(),
            );
            can(item, "CLEAN", format!("Clean {} ({size})?", c.id))
        })
        .collect()
}

fn baseline() -> Vec<Item> {
    let report = compliance::run(Path::new("/"));
    let mut items = Vec::new();
    for c in report.checks {
        if c.status == compliance::Status::Pass && !c.applied {
            continue;
        }
        let state = match c.status {
            compliance::Status::Pass => "fixed",
            compliance::Status::Fail => "fail",
            compliance::Status::Unknown => "not read",
        };
        let mut item = row(
            format!("{state:<8} {}", c.title),
            format!(
                "{}\nWanted: {}\nFound: {}\n\n{}",
                c.title,
                c.want,
                c.found,
                compliance::DISCLAIMER
            ),
            c.fix.clone().unwrap_or_default(),
        );
        if let Some(id) = &c.fix {
            item = if c.applied {
                can(item, "UNDO", format!("Put back what {id} changed?"))
            } else {
                can(item, "FIX", format!("Apply {id}? It can be undone here."))
            };
        }
        items.push(item);
    }
    items
}

fn advisories() -> Vec<Item> {
    match cve::prioritize() {
        Ok(found) => found
            .advisories
            .into_iter()
            .map(|a| {
                let mark = if a.exploited.is_empty() { " " } else { "!" };
                let used = if a.exploited.is_empty() {
                    String::new()
                } else {
                    format!("\nUsed in attacks: {}", a.exploited.join(", "))
                };
                row(
                    format!("{mark} {:>3} CVE  {}", a.cves.len(), a.source),
                    format!(
                        "{}\n{} -> {}\nPackages: {}{used}\n\n{}\n\nInstall with U on the main screen.",
                        a.source,
                        a.old,
                        a.new,
                        a.packages.join(", "),
                        a.cves.join(" ")
                    ),
                    a.source.clone(),
                )
            })
            .collect(),
        Err(e) => vec![row(
            "Cannot read".into(),
            format!("{e:#}"),
            String::new(),
        )],
    }
}

fn broken() -> Vec<Item> {
    health::read()
        .into_iter()
        .map(|b| {
            let item = row(
                format!("{:<9} {}", b.kind, b.name),
                format!("{} {}\n{}\n\n{}", b.kind, b.name, b.state, b.log.join("\n")),
                format!("{}:{}", b.kind, b.name),
            );
            can(item, "RESTART", format!("Restart {}?", b.name))
        })
        .collect()
}

fn logs() -> Vec<Item> {
    logrotate::scan()
        .into_iter()
        .map(|l| {
            let size = cleanup::human(l.bytes);
            let by = l
                .covered_by
                .clone()
                .unwrap_or_else(|| "nothing rotates it".into());
            let item = row(
                format!("{size:>9}  {}", l.path),
                format!("{}\n{size}\nRotation: {by}", l.path),
                l.path.clone(),
            );
            if l.ours {
                can(item, "UNDO", format!("Remove the rule for {}?", l.path))
            } else if l.covered_by.is_none() {
                can(item, "ROTATE", format!("Rotate {} daily?", l.path))
            } else {
                item
            }
        })
        .collect()
}

/// What is offered for the nightly backup when nothing is set up yet.
const USUAL: [&str; 3] = ["/etc", "/home", "/srv"];

fn backups() -> Vec<Item> {
    let status = backup::status();
    let about = if status.paths.is_empty() {
        "No nightly backup is set up.".to_owned()
    } else {
        format!(
            "Every night: {}\nCopies kept: {}\nTimer: {}\nNext: {}",
            status.paths.join(", "),
            status.keep,
            if status.timer_active { "on" } else { "off" },
            status.next
        )
    };
    let about = format!(
        "{about}\n\nThe archives stay on this server, so they do not protect against losing its disk.\nOther folders: ht backup setup --path DIR"
    );
    let mut items = Vec::new();
    if status.paths.is_empty() {
        let item = row(
            format!("Set up: {} every night", USUAL.join(" ")),
            about,
            "setup".into(),
        );
        items.push(can(item, "BACKUP", "Set up the nightly backup?".into()));
    } else {
        let now = row("Make a copy now".into(), about.clone(), "run".into());
        items.push(can(now, "RUN", "Make a copy now?".into()));
        let check = row(
            "Check the newest copy".into(),
            about.clone(),
            "verify".into(),
        );
        items.push(can(
            check,
            "VERIFY",
            "Unpack the newest copy and count?".into(),
        ));
        let off = row("Turn the nightly copy off".into(), about, "off".into());
        items.push(can(off, "BACKUP", "Turn the nightly backup off?".into()));
    }
    for a in status.archives {
        let item = row(
            format!("{:>9}  {}", cleanup::human(a.bytes), a.name),
            format!(
                "{}\nEnter unpacks it into a new folder; nothing is overwritten.",
                a.name
            ),
            format!("restore:{}", a.name),
        );
        items.push(can(item, "RESTORE", format!("Unpack {}?", a.name)));
    }
    items
}

pub fn folder(path: &str) -> Vec<Item> {
    match disktree::list(path) {
        Ok(tree) => tree
            .entries
            .into_iter()
            .map(|e| {
                let size = cleanup::human(e.bytes);
                let slash = if e.dir { "/" } else { "" };
                let name = e.path.rsplit('/').next().unwrap_or_default();
                let item = row(
                    format!("{size:>9}  {name}{slash}"),
                    format!(
                        "{}\n{size}\n\nEnter: open the folder. Backspace: go up.\n{}",
                        e.path,
                        if e.removable {
                            "d: delete (for good)."
                        } else {
                            "This place is not for deleting."
                        }
                    ),
                    if e.dir {
                        format!("{}/", e.path)
                    } else {
                        e.path.clone()
                    },
                );
                if e.removable {
                    can(item, "DELETE", format!("Delete {} for good?", e.path))
                } else {
                    item
                }
            })
            .collect(),
        Err(e) => vec![row("Cannot read".into(), format!("{e:#}"), String::new())],
    }
}

pub fn services() -> Vec<Item> {
    // Those still running old code after an upgrade are marked.
    let old = ops::services_to_restart().unwrap_or_default();
    let list = match services::list() {
        Ok(list) => list,
        Err(e) => {
            return vec![row("Cannot read".into(), format!("{e:#}"), String::new())];
        }
    };
    list.into_iter()
        .map(|s| {
            let stale = old.contains(&s.name);
            let mut detail = format!(
                "{}\n\nState: {} ({})\nAt boot: {}",
                s.about,
                s.state,
                s.sub,
                if s.boot.is_empty() { "-" } else { &s.boot }
            );
            if stale {
                detail.push_str("\n\nRuns code that has since been updated: restart it.");
            }
            if !s.controllable {
                detail.push_str("\n\nHostTuner does not touch this one: it can cut you off.");
            }
            let mut item = row(
                format!(
                    "{:<8} {}{}",
                    s.sub,
                    s.name.trim_end_matches(".service"),
                    if stale { " *" } else { "" }
                ),
                String::new(),
                s.name.clone(),
            );
            if s.controllable {
                let running = s.state == "active";
                let (word, verb) = if running {
                    ("RESTART", "Restart")
                } else {
                    ("START", "Start")
                };
                item = can(item, word, format!("{verb} {}?", s.name));
                detail.push_str(&format!("\n\nEnter: {}", verb.to_lowercase()));
                if running && s.stoppable {
                    item.more.push(('s', "STOP", format!("Stop {}?", s.name)));
                    detail.push_str("\ns: stop");
                }
                if s.boot == "disabled" {
                    item.more
                        .push(('e', "ENABLE", format!("Start {} at boot?", s.name)));
                    detail.push_str("\ne: start at boot");
                } else if s.boot == "enabled" && s.stoppable {
                    item.more
                        .push(('e', "DISABLE", format!("Do not start {} at boot?", s.name)));
                    detail.push_str("\ne: do not start at boot");
                }
            }
            item.detail = detail;
            item
        })
        .collect()
}

fn timers() -> Vec<Item> {
    let report = schedule::report();
    let mut items = Vec::new();
    for t in report.timers {
        let detail = format!(
            "Starts: {}\nNext: {}\nLast: {}\n{}",
            t.activates,
            if t.next.is_empty() { "-" } else { &t.next },
            if t.last.is_empty() { "-" } else { &t.last },
            if t.enabled { "On." } else { "Switched off." }
        );
        let label = format!("{}{}", t.unit, if t.enabled { "" } else { "  (off)" });
        let mut item = can(
            row(label, detail, t.unit.clone()),
            "RUN",
            format!("Run the service of {} now?", t.unit),
        );
        if !t.kept {
            let (word, question) = if t.enabled {
                (
                    "OFF",
                    format!(
                        "Switch {} off? It will not fire until it is switched on.",
                        t.unit
                    ),
                )
            } else {
                ("ON", format!("Switch {} on?", t.unit))
            };
            item.more.push(('o', word, question));
            item.detail
                .push_str("\n\nEnter: run now\no: switch off or on");
        }
        items.push(item);
    }
    for j in report.jobs {
        let detail = format!(
            "Cron job\nWhen: {}\nUser: {}\nCommand: {}\nWritten in: {}",
            j.schedule, j.user, j.command, j.source
        );
        let label = format!("cron  {}  {}", j.schedule, j.command);
        let mut item = row(label, detail, j.name.clone());
        if j.own {
            item = can(item, "JOB", format!("Remove the job {}?", j.name));
        }
        items.push(item);
    }
    items
}

fn people() -> Vec<Item> {
    let found = match accounts::read() {
        Ok(found) => found,
        Err(e) => return vec![row("Cannot read".into(), format!("{e:#}"), String::new())],
    };
    found
        .users
        .into_iter()
        .map(|u| {
            let sudo = u.groups.iter().any(|g| g == "sudo");
            let detail = format!(
                "Home: {}\nShell: {}\nGroups: {}\nSSH keys: {}\n{}",
                u.home,
                u.shell,
                u.groups.join(", "),
                u.keys,
                if u.locked { "Switched off." } else { "Active." }
            );
            let label = format!(
                "{}{}{}",
                u.name,
                if sudo { "  (sudo)" } else { "" },
                if u.locked { "  (off)" } else { "" }
            );
            let mut item = row(label, detail, u.name.clone());
            if u.uid != 0 {
                let (word, question) = if u.locked {
                    ("UNLOCK", format!("Switch {} on again?", u.name))
                } else {
                    (
                        "LOCK",
                        format!("Switch {} off? Nothing is deleted.", u.name),
                    )
                };
                item = can(item, word, question);
                let question = if sudo {
                    format!("Take sudo away from {}?", u.name)
                } else {
                    format!("Give {} sudo: full control of this server?", u.name)
                };
                item.more.push(('o', "CHANGE", question));
                item.detail
                    .push_str("\n\nEnter: switch off or on\no: give or take sudo");
            }
            item
        })
        .collect()
}

/// The entries of a folder for the file browser; the key of a folder ends with `/`.
pub fn files(path: &str) -> Vec<Item> {
    let found = match crate::files::list(path) {
        Ok(found) => found,
        Err(e) => {
            return vec![Item {
                label: "This folder cannot be opened".into(),
                detail: format!("{e:#}"),
                key: String::new(),
                action: None,
                more: Vec::new(),
            }];
        }
    };
    let base = found.path.trim_end_matches('/').to_owned();
    found
        .entries
        .into_iter()
        .map(|e| {
            let slash = if e.folder { "/" } else { "" };
            Item {
                label: format!("{}{slash}", e.name),
                detail: format!(
                    "{}{slash}\n\nSize: {} bytes\nChanged: {}\nOwner: {}:{}\nPermissions: {}\n\n{}",
                    e.name,
                    e.size,
                    crate::tui_tools::utc(u64::try_from(e.modified).unwrap_or(0)),
                    e.owner,
                    e.group,
                    e.mode,
                    if e.folder {
                        "Enter opens the folder."
                    } else {
                        "Enter shows the contents."
                    }
                ),
                key: format!("{base}/{}{slash}", e.name),
                action: None,
                more: Vec::new(),
            }
        })
        .collect()
}

pub fn contents(path: &str) -> String {
    match crate::files::view(path) {
        Ok(v) if v.binary => format!("{path}\n\nNot a text file, {} bytes.", v.size),
        Ok(v) => {
            // Control characters in a file must not reach the terminal.
            let text: String = v
                .text
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .collect();
            let cut = if v.truncated {
                "\n… only the beginning is shown"
            } else {
                ""
            };
            let numbered: Vec<String> = text
                .replace('\t', "    ")
                .lines()
                .enumerate()
                .map(|(at, line)| format!("{:>4} │ {line}", at + 1))
                .collect();
            format!("{path}\n\n{}{cut}", numbered.join("\n"))
        }
        Err(e) => format!("{path}\n\n{e:#}"),
    }
}

pub fn file_job(kind: char, from: String, to: String) -> Job {
    Box::new(move || match kind {
        'n' => crate::files::make_folder(&to),
        'm' => crate::files::transfer(&from, &to, false),
        'c' => crate::files::transfer(&from, &to, true),
        'p' => crate::files::set_mode(&from, &to),
        _ => crate::files::delete(&from),
    })
}

pub fn items(tool: Tool) -> Vec<Item> {
    match tool {
        Tool::Cleanup => cleanups(),
        Tool::Baseline => baseline(),
        Tool::Cve => advisories(),
        Tool::Broken => broken(),
        Tool::Logs => logs(),
        Tool::Backups => backups(),
        Tool::People => people(),
        Tool::Timers => timers(),
        _ => Vec::new(),
    }
}

/// What runs after the word was typed for the row with this key.
pub fn job(tool: Tool, key: String, word: &str) -> Job {
    let undo = word == "UNDO";
    match tool {
        Tool::Cleanup => Box::new(move || cleanup::clean(&[key])),
        Tool::Baseline => Box::new(move || {
            if undo {
                cisfix::undo(Path::new("/"), &key)
            } else {
                cisfix::apply(Path::new("/"), &key)
            }
        }),
        Tool::Logs => Box::new(move || {
            if undo {
                logrotate::undo(&key)
            } else {
                logrotate::set_up(&key)
            }
        }),
        Tool::Backups => Box::new(move || match key.split_once(':') {
            Some(("restore", name)) => backup::restore(name),
            _ => match key.as_str() {
                "run" => backup::run(),
                "verify" => backup::verify(),
                "off" => backup::remove(),
                _ => {
                    let paths: Vec<String> = USUAL
                        .iter()
                        .filter(|p| Path::new(p).is_dir())
                        .map(|p| (*p).to_owned())
                        .collect();
                    backup::set_up(&paths, 7, false, "", "")
                }
            },
        }),
        Tool::Broken => Box::new(move || {
            let (kind, name) = key.split_once(':').unwrap_or(("", ""));
            let program = if kind == "container" {
                "docker"
            } else {
                "systemctl"
            };
            let out = std::process::Command::new(program)
                .args(["restart", "--", name])
                .output()?;
            anyhow::ensure!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            Ok(format!("{name} was restarted."))
        }),
        Tool::Tree => Box::new(move || disktree::remove(key.trim_end_matches('/'))),
        Tool::Services => {
            let action = word.to_ascii_lowercase();
            Box::new(move || {
                services::control(&action, &key).map(|()| format!("{key}: {action} done."))
            })
        }
        Tool::Timers => {
            let word = word.to_owned();
            Box::new(move || match word.as_str() {
                "RUN" => schedule::run_now(&key),
                "JOB" => schedule::remove(&key),
                other => schedule::switch(&key, other == "ON"),
            })
        }
        Tool::People => {
            let word = word.to_owned();
            Box::new(move || {
                if word == "CHANGE" {
                    let member = accounts::read()?
                        .users
                        .iter()
                        .any(|u| u.name == key && u.groups.iter().any(|g| g == "sudo"));
                    accounts::set_group(&key, "sudo", !member)?;
                } else {
                    accounts::set_locked(&key, word == "LOCK")?;
                }
                Ok("Done.".to_owned())
            })
        }
        _ => Box::new(|| Ok(String::new())),
    }
}
