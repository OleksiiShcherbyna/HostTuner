//! Looking at Docker containers and starting, stopping or restarting one by name.
//! Reading changes nothing. The three actions each touch exactly one container the person named,
//! after the word typed in the client; nothing is created, removed or rebuilt.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Item {
    pub name: String,
    pub image: String,
    /// running, exited, paused, restarting …
    pub state: String,
    /// "Up 3 hours", "Exited (1) 2 days ago".
    pub status: String,
    pub ports: String,
    /// Percent of one CPU, when the container runs.
    pub cpu: Option<f64>,
    pub memory_percent: Option<f64>,
    pub memory_usage: String,
}

/// What Docker accepts as a name; anything else (a dash first, a space, a slash) is refused
/// before a command is built.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 128
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

fn json_lines(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|l| serde_json::from_str(l.trim()).ok())
        .collect()
}

fn percent(v: &Value) -> Option<f64> {
    v.as_str()?.trim_end_matches('%').trim().parse().ok()
}

pub fn parse(ps: &str, stats: &str) -> Vec<Item> {
    let stats = json_lines(stats);
    let mut items: Vec<Item> = json_lines(ps)
        .iter()
        .map(|c| {
            let text = |k: &str| c[k].as_str().unwrap_or_default().to_owned();
            let name = text("Names");
            let live = stats.iter().find(|s| s["Name"].as_str() == Some(&name));
            Item {
                image: text("Image"),
                state: text("State"),
                status: text("Status"),
                ports: text("Ports"),
                cpu: live.and_then(|s| percent(&s["CPUPerc"])),
                memory_percent: live.and_then(|s| percent(&s["MemPerc"])),
                memory_usage: live
                    .and_then(|s| s["MemUsage"].as_str())
                    .unwrap_or_default()
                    .to_owned(),
                name,
            }
        })
        .collect();
    // Running ones first, then by name.
    items.sort_by(|a, b| {
        (b.state == "running")
            .cmp(&(a.state == "running"))
            .then(a.name.cmp(&b.name))
    });
    items
}

fn docker(args: &[&str]) -> Result<std::process::Output> {
    Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("docker is not installed or not reachable")
}

pub fn list() -> Result<Vec<Item>> {
    let ps = docker(&["ps", "-a", "--no-trunc", "--format", "{{json .}}"])?;
    ensure!(
        ps.status.success(),
        "docker ps failed: {}",
        String::from_utf8_lossy(&ps.stderr).trim()
    );
    // Without numbers for the stopped ones; a failure here only means no numbers.
    let stats = docker(&["stats", "--no-stream", "--format", "{{json .}}"])
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    Ok(parse(&String::from_utf8_lossy(&ps.stdout), &stats))
}

/// The last lines of the log of one container, errors and output together.
pub fn logs(name: &str, tail: u32) -> Result<String> {
    ensure!(valid_name(name), "Unexpected container name");
    let tail = tail.clamp(10, 2000).to_string();
    let out = docker(&["logs", "--tail", &tail, "--timestamps", name])?;
    ensure!(
        out.status.success(),
        "docker logs failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}

pub const ACTIONS: [&str; 3] = ["start", "stop", "restart"];

pub fn act(action: &str, name: &str) -> Result<()> {
    ensure!(ACTIONS.contains(&action), "Unknown action");
    ensure!(valid_name(name), "Unexpected container name");
    let out = docker(&[action, name])?;
    ensure!(
        out.status.success(),
        "docker {action} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_reach_the_docker_command() {
        for ok in ["web", "my-app_1", "a.b", "0cache"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            "-rf",
            "a b",
            "a/b",
            "a;b",
            "$(x)",
            "--all",
            &"x".repeat(129),
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(act("rm", "web").is_err());
        assert!(act("stop", "--all").is_err());
        assert!(logs("-f", 10).is_err());
    }

    #[test]
    fn running_containers_come_first_with_their_numbers() {
        let ps = r#"{"Names":"zeta","Image":"nginx","State":"exited","Status":"Exited (0) 2 days ago","Ports":""}
{"Names":"api","Image":"app:1","State":"running","Status":"Up 3 hours","Ports":"0.0.0.0:8080->80/tcp"}
not json
"#;
        let stats =
            r#"{"Name":"api","CPUPerc":"12.50%","MemPerc":"3.10%","MemUsage":"120MiB / 3.8GiB"}"#;
        let items = parse(ps, stats);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "api");
        assert_eq!(items[0].cpu, Some(12.5));
        assert_eq!(items[0].memory_percent, Some(3.1));
        assert_eq!(items[1].name, "zeta");
        assert_eq!(items[1].cpu, None);
    }
}
