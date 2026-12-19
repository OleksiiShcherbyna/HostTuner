//! Large logs that nothing rotates, and a rotation rule for one of them: a file of its own in
//! /etc/logrotate.d, checked by logrotate before it stays, removed again by `undo`.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
};

const PREFIX: &str = "tunewright-";

#[derive(Debug, Clone, Serialize)]
pub struct Log {
    pub path: String,
    pub bytes: u64,
    /// The configuration file that already names it.
    pub covered_by: Option<String>,
    /// That file was written by HostTuner, so it can be taken back.
    pub ours: bool,
}

/// `*` matches within one path part, as logrotate's globs do.
pub fn matches(pattern: &str, path: &str) -> bool {
    fn part(p: &[u8], s: &[u8]) -> bool {
        match p.split_first() {
            None => s.is_empty(),
            Some((b'*', rest)) => (0..=s.len()).any(|i| part(rest, &s[i..])),
            Some((b'?', rest)) => !s.is_empty() && part(rest, &s[1..]),
            Some((c, rest)) => s.first() == Some(c) && part(rest, &s[1..]),
        }
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    a.len() == b.len()
        && a.iter()
            .zip(&b)
            .all(|(p, s)| part(p.as_bytes(), s.as_bytes()))
}

/// The paths a configuration names: everything before each `{`.
pub fn patterns(config: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = Vec::new();
    let mut inside = false;
    for line in config.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if inside {
            inside = !line.starts_with('}');
            continue;
        }
        let (head, opens) = match line.split_once('{') {
            Some((head, _)) => (head, true),
            None => (line, false),
        };
        pending.extend(
            head.split_whitespace()
                .map(|w| w.trim_matches('"'))
                .filter(|w| w.starts_with('/'))
                .map(str::to_owned),
        );
        if opens {
            found.append(&mut pending);
            inside = !line.ends_with('}');
        }
    }
    found
}

fn configs() -> Vec<(String, Vec<String>)> {
    let mut files = vec!["/etc/logrotate.conf".to_owned()];
    if let Ok(dir) = std::fs::read_dir("/etc/logrotate.d") {
        files.extend(
            dir.filter_map(Result::ok)
                .map(|e| e.path().to_string_lossy().into_owned()),
        );
    }
    files
        .into_iter()
        .filter_map(|f| {
            let text = std::fs::read_to_string(&f).ok()?;
            Some((f, patterns(&text)))
        })
        .collect()
}

/// Logs over 50 MB, largest first.
pub fn scan() -> Vec<Log> {
    let out = Command::new("find")
        .args(["/var/log", "-xdev", "-type", "f", "-size", "+50M"])
        .args(["-not", "-path", "*/journal/*"])
        .args([
            "(", "-name", "*.log", "-o", "-name", "*.json", "-o", "-name", "syslog", ")",
        ])
        .args(["-printf", "%s\t%p\n"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let configs = configs();
    let mut logs: Vec<Log> = text
        .lines()
        .filter_map(|l| {
            let (n, path) = l.split_once('\t')?;
            let covered_by = configs
                .iter()
                .find(|(_, list)| list.iter().any(|p| matches(p, path)))
                .map(|(file, _)| file.clone());
            Some(Log {
                ours: covered_by
                    .as_deref()
                    .is_some_and(|f| f.contains(&format!("/{PREFIX}"))),
                path: path.to_owned(),
                bytes: n.parse().ok()?,
                covered_by,
            })
        })
        .collect();
    logs.sort_by_key(|l| std::cmp::Reverse(l.bytes));
    logs
}

fn valid(path: &str) -> bool {
    path.starts_with("/var/log/")
        && !path.contains("..")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
}

fn rule_file(path: &str) -> String {
    let name: String = path
        .trim_start_matches("/var/log/")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("/etc/logrotate.d/{PREFIX}{name}")
}

/// The name that belongs to a numeric id in `/etc/passwd` or `/etc/group` (logrotate takes
/// names, not numbers); the number itself when no name is found.
pub fn id_name(file: &str, id: u32) -> String {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                let mut f = l.split(':');
                let name = f.next()?;
                (f.nth(1)? == id.to_string()).then(|| name.to_owned())
            })
        })
        .unwrap_or_else(|| id.to_string())
}

/// Daily, at once above 100 MB, a week kept compressed. `copytruncate` leaves the writing
/// program's open file in place, so nothing has to be restarted.
pub fn rule(path: &str, su: Option<(String, String)>) -> String {
    let su = su.map_or(String::new(), |(u, g)| format!("    su {u} {g}\n"));
    format!(
        "# Written by HostTuner.\n{path} {{\n{su}    daily\n    maxsize 100M\n    rotate 7\n    \
         compress\n    delaycompress\n    missingok\n    notifempty\n    copytruncate\n}}\n"
    )
}

pub fn set_up(path: &str) -> Result<String> {
    ensure!(valid(path), "Only a log under /var/log with a plain name");
    ensure!(Path::new(path).is_file(), "{path} is not there");
    ensure!(
        !configs()
            .iter()
            .any(|(_, list)| list.iter().any(|p| matches(p, path))),
        "{path} is already named in a logrotate configuration"
    );
    // logrotate refuses a folder others can write to unless told whom to act as.
    let folder = std::fs::metadata(Path::new(path).parent().context("no folder")?)?;
    let su = (folder.mode() & 0o022 != 0).then(|| {
        (
            id_name("/etc/passwd", folder.uid()),
            id_name("/etc/group", folder.gid()),
        )
    });
    let file = rule_file(path);
    std::fs::write(&file, rule(path, su)).with_context(|| format!("could not write {file}"))?;
    let check = Command::new("logrotate").args(["-d", &file]).output();
    let problem = match &check {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stderr);
            (!o.status.success() || text.contains("error:")).then(|| text.trim().to_owned())
        }
        Err(e) => Some(format!("logrotate is not installed: {e}")),
    };
    if let Some(problem) = problem {
        let _ = std::fs::remove_file(&file);
        anyhow::bail!("logrotate did not accept the rule, so it was removed: {problem}");
    }
    Ok(format!(
        "Wrote {file}. It takes effect at the next daily run of logrotate."
    ))
}

/// Removes the rule written for this log.
pub fn undo(path: &str) -> Result<String> {
    ensure!(valid(path), "Only a log under /var/log with a plain name");
    let file = rule_file(path);
    std::fs::remove_file(&file).with_context(|| format!("no rule of ours at {file}"))?;
    Ok(format!("Removed {file}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_already_named_is_recognised() {
        let text = "weekly\n/var/log/syslog\n/var/log/mail.log\n{\n  rotate 4\n  postrotate\n    /usr/lib/x\n  endscript\n}\n\"/var/log/nginx/*.log\" {\n daily\n}\n";
        let found = patterns(text);
        assert_eq!(
            found,
            [
                "/var/log/syslog",
                "/var/log/mail.log",
                "/var/log/nginx/*.log"
            ]
        );
        assert!(matches(&found[2], "/var/log/nginx/access.log"));
        assert!(!matches(&found[2], "/var/log/nginx/old/access.log"));
        assert!(
            rule("/var/log/a.log", Some(("root".into(), "syslog".into())))
                .contains("su root syslog")
        );
        assert_eq!(id_name("/etc/passwd", 0), "root");
        assert!(!valid("/var/log/../etc/x") && !valid("/etc/x") && !valid("/var/log/a b"));
        assert_eq!(
            rule_file("/var/log/suricata/eve.json"),
            "/etc/logrotate.d/tunewright-suricata-eve-json"
        );
    }
}
