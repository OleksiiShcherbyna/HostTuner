//! What has fallen over: failed systemd units and containers that keep restarting, ended with an
//! error or report themselves unhealthy, each with the last lines it wrote. Changes nothing.
use serde::Serialize;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize)]
pub struct Broken {
    /// `service` or `container`.
    pub kind: &'static str,
    pub name: String,
    pub state: String,
    pub log: Vec<String>,
}

fn run(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map(|o| {
            // Containers write to either stream.
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            text
        })
        .unwrap_or_default()
}

fn last_lines(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(8)..]
        .iter()
        .map(|l| l.chars().take(300).collect())
        .collect()
}

/// `systemctl list-units --state=failed --plain --no-legend`.
pub fn parse_failed(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            l.split_whitespace().find(|w| {
                // Only unit names: without systemd the command answers with an error text.
                [
                    ".service", ".timer", ".socket", ".mount", ".path", ".target", ".scope",
                    ".swap",
                ]
                .iter()
                .any(|end| w.ends_with(end))
            })
        })
        .map(str::to_owned)
        .collect()
}

/// `name|status` lines of `docker ps -a`: those that are not well.
pub fn parse_containers(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.split_once('|'))
        .filter(|(_, status)| {
            status.starts_with("Restarting")
                || status.contains("(unhealthy)")
                || (status.starts_with("Exited (") && !status.starts_with("Exited (0)"))
                || status.starts_with("Dead")
        })
        .map(|(n, s)| (n.to_owned(), s.to_owned()))
        .collect()
}

/// Names only, for the background check.
pub fn names() -> Vec<String> {
    let units = parse_failed(&run(
        "systemctl",
        &["list-units", "--state=failed", "--plain", "--no-legend"],
    ));
    let ps = run(
        "docker",
        &["ps", "-a", "--format", "{{.Names}}|{{.Status}}"],
    );
    units
        .into_iter()
        .chain(parse_containers(&ps).into_iter().map(|c| c.0))
        .collect()
}

pub fn read() -> Vec<Broken> {
    let units = parse_failed(&run(
        "systemctl",
        &["list-units", "--state=failed", "--plain", "--no-legend"],
    ));
    let mut found: Vec<Broken> = units
        .into_iter()
        .take(20)
        .map(|name| Broken {
            kind: "service",
            log: last_lines(&run(
                "journalctl",
                &["-u", &name, "-n", "8", "--no-pager", "-o", "cat"],
            )),
            state: "failed".into(),
            name,
        })
        .collect();
    let ps = run(
        "docker",
        &["ps", "-a", "--format", "{{.Names}}|{{.Status}}"],
    );
    found.extend(
        parse_containers(&ps)
            .into_iter()
            .take(20)
            .map(|(name, state)| Broken {
                kind: "container",
                log: last_lines(&run("docker", &["logs", "--tail", "8", &name])),
                name,
                state,
            }),
    );
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_broken_is_listed() {
        assert_eq!(
            parse_failed("nginx.service loaded failed failed A web server\n"),
            ["nginx.service"]
        );
        assert!(parse_failed("System has not been booted with systemd (PID 1).\n").is_empty());
        let ps = "a|Up 3 hours\nb|Up 2 days (unhealthy)\nc|Exited (0) 1 day ago\nd|Exited (137) 1 hour ago\ne|Restarting (1) 5 seconds ago\n";
        let names: Vec<String> = parse_containers(ps).into_iter().map(|c| c.0).collect();
        assert_eq!(names, ["b", "d", "e"]);
        assert_eq!(last_lines("1\n\n2\n3\n4\n5\n6\n7\n8\n9\n").len(), 8);
    }
}
