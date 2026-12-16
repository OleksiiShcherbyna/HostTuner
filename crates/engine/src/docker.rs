//! Looking at Docker containers and starting, stopping or restarting one by name.
//! Reading changes nothing. The three actions each touch exactly one container the person named,
//! after the word typed in the client. A removal is planned first (`plan`): the container, its
//! own volumes and its image, each only when nothing else uses it.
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
    /// The compose project it belongs to, when it was started by compose.
    pub project: String,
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

/// One label out of docker's `a=b,c=d` text.
fn label_of(labels: &str, key: &str) -> String {
    labels
        .split(',')
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .unwrap_or_default()
        .to_owned()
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
                project: label_of(&text("Labels"), "com.docker.compose.project"),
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

/// What Docker's own storage takes: images, containers, volumes, build cache (type, size).
pub fn usage() -> Vec<(String, String)> {
    docker(&["system", "df", "--format", "{{json .}}"])
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .map(|t| {
            json_lines(&t)
                .iter()
                .filter_map(|v| {
                    Some((
                        v["Type"].as_str()?.to_owned(),
                        v["Size"].as_str()?.to_owned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn list() -> Result<Vec<Item>> {
    // The counters take seconds to sample; ask for the list meanwhile.
    let (ps, stats) = std::thread::scope(|scope| {
        let stats = scope.spawn(|| {
            docker(&["stats", "--no-stream", "--format", "{{json .}}"])
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default()
        });
        let ps = docker(&["ps", "-a", "--no-trunc", "--format", "{{json .}}"]);
        (ps, stats.join().unwrap_or_default())
    });
    let ps = ps?;
    ensure!(
        ps.status.success(),
        "docker ps failed: {}",
        String::from_utf8_lossy(&ps.stderr).trim()
    );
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

/// Names Docker gives volumes and image ids; nothing that could be read as an option.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-:/@".contains(c))
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Mount {
    /// `volume` or `bind`: a bind mount is a folder of the server and is never deleted.
    pub kind: String,
    pub name: String,
    pub source: String,
    pub destination: String,
    /// The other containers that use the same volume. A shared volume is never deleted.
    pub shared_with: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RemovalPlan {
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub running: bool,
    pub mounts: Vec<Mount>,
    /// The other containers made from the same image.
    pub image_shared_with: Vec<String>,
}

impl RemovalPlan {
    /// The volumes that go with the container: its own, not shared.
    pub fn own_volumes(&self) -> Vec<&Mount> {
        self.mounts
            .iter()
            .filter(|m| m.kind == "volume" && m.shared_with.is_empty() && plain(&m.name))
            .collect()
    }
    pub fn image_removable(&self) -> bool {
        self.image_shared_with.is_empty() && plain(&self.image_id)
    }
}

/// `inspected` is `docker inspect` of every container on the server.
pub fn build_plan(name: &str, inspected: &[Value]) -> Result<RemovalPlan> {
    ensure!(valid_name(name), "Unexpected container name");
    let clean = |v: &Value| {
        v["Name"]
            .as_str()
            .unwrap_or_default()
            .trim_start_matches('/')
            .to_owned()
    };
    let me = inspected
        .iter()
        .find(|c| clean(c) == name)
        .context("There is no container of this name")?;
    let image_id = me["Image"].as_str().unwrap_or_default().to_owned();
    let others: Vec<&Value> = inspected.iter().filter(|c| clean(c) != name).collect();
    let mounts = me["Mounts"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|m| {
                    let kind = m["Type"].as_str().unwrap_or_default().to_owned();
                    let volume = m["Name"].as_str().unwrap_or_default().to_owned();
                    let shared_with = if kind == "volume" {
                        others
                            .iter()
                            .filter(|o| {
                                o["Mounts"].as_array().is_some_and(|ms| {
                                    ms.iter()
                                        .any(|x| x["Name"].as_str() == Some(volume.as_str()))
                                })
                            })
                            .map(|o| clean(o))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    Mount {
                        kind,
                        name: volume,
                        source: m["Source"].as_str().unwrap_or_default().to_owned(),
                        destination: m["Destination"].as_str().unwrap_or_default().to_owned(),
                        shared_with,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(RemovalPlan {
        name: name.to_owned(),
        image: me["Config"]["Image"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        running: me["State"]["Running"].as_bool().unwrap_or(false),
        mounts,
        image_shared_with: others
            .iter()
            .filter(|o| o["Image"].as_str() == Some(image_id.as_str()))
            .map(|o| clean(o))
            .collect(),
        image_id,
    })
}

/// What removing this container would take with it. Reads only.
pub fn plan(name: &str) -> Result<RemovalPlan> {
    ensure!(valid_name(name), "Unexpected container name");
    let ids = docker(&["ps", "-a", "-q", "--no-trunc"])?;
    ensure!(ids.status.success(), "docker ps failed");
    let ids: Vec<String> = String::from_utf8_lossy(&ids.stdout)
        .lines()
        .map(str::to_owned)
        .filter(|l| l.chars().all(|c| c.is_ascii_hexdigit()) && !l.is_empty())
        .collect();
    ensure!(!ids.is_empty(), "There are no containers");
    let mut args = vec!["inspect"];
    args.extend(ids.iter().map(String::as_str));
    let out = docker(&args)?;
    ensure!(
        out.status.success(),
        "docker inspect failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let all: Vec<Value> =
        serde_json::from_slice(&out.stdout).context("docker inspect answered oddly")?;
    build_plan(name, &all)
}

/// Removes the container, then, when asked, its own volumes and its image. Planned again just
/// before, so what goes is what the server holds now. Returns one line for each step.
pub fn remove(name: &str, volumes: bool, image: bool) -> Result<Vec<String>> {
    let plan = plan(name)?;
    let mut done = Vec::new();
    let out = docker(&["rm", "-f", name])?;
    ensure!(
        out.status.success(),
        "docker rm failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    done.push(format!("Removed container {name}"));
    let mut step = |what: String, args: &[&str]| {
        match docker(args) {
            Ok(o) if o.status.success() => done.push(what),
            Ok(o) => done.push(format!(
                "Could not remove {}: {}",
                what.trim_start_matches("Removed "),
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Err(e) => done.push(format!("{e:#}")),
        };
    };
    if volumes {
        for m in plan.own_volumes() {
            step(
                format!("Removed volume {}", m.name),
                &["volume", "rm", &m.name],
            );
        }
    }
    if image && plan.image_removable() {
        step(
            format!("Removed image {}", plan.image),
            &["rmi", &plan.image_id],
        );
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removal_takes_only_what_nothing_else_uses() {
        let all: Vec<Value> = serde_json::from_str(
            r#"[
          {"Name":"/web","Image":"sha256:aa","Config":{"Image":"nginx:1"},"State":{"Running":true},
           "Mounts":[{"Type":"volume","Name":"webdata","Source":"/v/webdata","Destination":"/data"},
                     {"Type":"volume","Name":"shared","Source":"/v/shared","Destination":"/s"},
                     {"Type":"bind","Name":"","Source":"/srv/site","Destination":"/site"}]},
          {"Name":"/worker","Image":"sha256:aa","Config":{"Image":"nginx:1"},"State":{"Running":false},
           "Mounts":[{"Type":"volume","Name":"shared","Source":"/v/shared","Destination":"/s"}]},
          {"Name":"/db","Image":"sha256:bb","Config":{"Image":"pg"},"State":{"Running":true},"Mounts":[]}
        ]"#,
        )
        .unwrap();
        let p = build_plan("web", &all).unwrap();
        assert!(p.running);
        assert_eq!(p.image_shared_with, ["worker"]);
        assert!(!p.image_removable());
        let own: Vec<&str> = p.own_volumes().iter().map(|m| m.name.as_str()).collect();
        assert_eq!(own, ["webdata"]);
        assert_eq!(p.mounts[1].shared_with, ["worker"]);
        // A bind mount is a folder of the server: never on the list of what goes.
        assert!(p.own_volumes().iter().all(|m| m.kind == "volume"));
        let db = build_plan("db", &all).unwrap();
        assert!(db.image_removable() && db.own_volumes().is_empty());
        assert!(build_plan("nope", &all).is_err());
        assert!(build_plan("--all", &all).is_err());
    }

    #[test]
    fn what_goes_to_docker_is_a_plain_name() {
        assert!(plain("webdata") && plain("sha256:abc") && plain("my.vol-1"));
        assert!(!plain("-v") && !plain("a b") && !plain("a;b") && !plain(""));
    }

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
        let ps = r#"{"Names":"zeta","Image":"nginx","State":"exited","Status":"Exited (0) 2 days ago","Ports":"","Labels":"a=b,com.docker.compose.project=shop,c=d"}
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
        assert_eq!(items[1].project, "shop");
        assert_eq!(items[0].project, "");
        assert_eq!(items[1].cpu, None);
    }
}
