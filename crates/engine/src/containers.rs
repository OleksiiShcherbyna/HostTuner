//! Read-only advice for Docker hosts: settings that cost CPU or let one container take the
//! whole server.
use anyhow::{Context, Result};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Container {
    pub name: String,
    /// Seconds between health checks, when the container has one.
    pub health_interval: Option<f64>,
    pub memory_limit: u64,
    pub restarts: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Report {
    pub containers: Vec<Container>,
    pub advice: Vec<String>,
}

pub fn parse_inspect(json: &str) -> Result<Vec<Container>> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json)?;
    Ok(list
        .iter()
        .map(|c| {
            let check = &c["Config"]["Healthcheck"];
            let runs = check["Test"]
                .as_array()
                .is_some_and(|t| t.first().and_then(|v| v.as_str()) != Some("NONE"));
            Container {
                name: c["Name"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches('/')
                    .to_owned(),
                // Docker stores nanoseconds; 0 means its default of 30 seconds.
                health_interval: runs.then(|| match check["Interval"].as_u64() {
                    Some(n) if n > 0 => n as f64 / 1e9,
                    _ => 30.0,
                }),
                memory_limit: c["HostConfig"]["Memory"].as_u64().unwrap_or(0),
                restarts: c["RestartCount"].as_u64().unwrap_or(0),
            }
        })
        .collect())
}

pub fn advise(containers: &[Container]) -> Vec<String> {
    let mut out = Vec::new();
    let names = |filter: &dyn Fn(&Container) -> bool| {
        let found: Vec<&str> = containers
            .iter()
            .filter(|c| filter(c))
            .map(|c| c.name.as_str())
            .collect();
        let mut text = found.iter().take(6).copied().collect::<Vec<_>>().join(", ");
        if found.len() > 6 {
            text.push_str(&format!(" and {} more", found.len() - 6));
        }
        (found.len(), text)
    };
    let checks: f64 = containers
        .iter()
        .filter_map(|c| c.health_interval)
        .map(|s| 60.0 / s)
        .sum();
    let (n, list) = names(&|c| c.health_interval.is_some_and(|s| s < 30.0));
    if n > 0 {
        out.push(format!(
            "{n} container(s) run a health check more often than every 30 s: {list}. All checks together start about {checks:.0} processes a minute, which costs CPU in dockerd and containerd. Raise `interval` where a slower answer is acceptable."
        ));
    }
    let (n, list) = names(&|c| c.memory_limit == 0);
    if n > 0 {
        out.push(format!(
            "{n} container(s) have no memory limit: {list}. A leak in one of them can push the whole server into swap or the OOM killer."
        ));
    }
    let (n, list) = names(&|c| c.restarts >= 5);
    if n > 0 {
        out.push(format!(
            "{n} container(s) restarted 5 times or more: {list}. Read their logs: docker logs NAME."
        ));
    }
    out
}

fn docker(args: &[&str]) -> Result<String> {
    let out = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("docker is not installed")?;
    anyhow::ensure!(
        out.status.success(),
        "docker did not answer: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn scan() -> Result<Report> {
    let ids = docker(&["ps", "-q"])?;
    let ids: Vec<&str> = ids.split_whitespace().collect();
    let containers = if ids.is_empty() {
        Vec::new()
    } else {
        let mut args = vec!["inspect"];
        args.extend(&ids);
        parse_inspect(&docker(&args)?)?
    };
    Ok(Report {
        advice: advise(&containers),
        containers,
    })
}

impl Report {
    pub fn render(&self) -> String {
        let mut out = format!("Containers running: {}\n", self.containers.len());
        if self.advice.is_empty() {
            out.push_str("Nothing to point out.\n");
        }
        for a in &self.advice {
            out.push_str(&format!("  • {a}\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequent_checks_and_missing_limits_are_named() {
        let json = r#"[
          {"Name":"/db","Config":{"Healthcheck":{"Test":["CMD","pg_isready"],"Interval":5000000000}},"HostConfig":{"Memory":0},"RestartCount":9},
          {"Name":"/web","Config":{"Healthcheck":{"Test":["NONE"]}},"HostConfig":{"Memory":1048576},"RestartCount":0}
        ]"#;
        let list = parse_inspect(json).unwrap();
        assert_eq!(list[0].health_interval, Some(5.0));
        assert_eq!(list[1].health_interval, None);
        let advice = advise(&list).join("\n");
        assert!(advice.contains("more often than every 30 s: db"));
        assert!(advice.contains("about 12 processes a minute"));
        assert!(advice.contains("no memory limit: db."));
        assert!(advice.contains("restarted 5 times"));
    }
}
