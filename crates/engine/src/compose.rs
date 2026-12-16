//! Docker Compose projects: read and save their file, restart, update with a look at how the
//! containers come up, and going back to what ran before when they do not.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};

const STATE: &str = "/var/lib/tunewright/compose";
const LARGEST: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Project {
    pub name: String,
    pub status: String,
    pub files: Vec<String>,
    /// Whether there is something to go back to.
    pub can_roll_back: bool,
}

/// What ran before a change: the file and the image behind every reference.
#[derive(Serialize, Deserialize, Default)]
struct Before {
    file: String,
    images: Vec<(String, String)>,
}

fn docker(args: &[&str]) -> Result<String> {
    let out = Command::new("docker")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .context("docker is not installed")?;
    ensure!(
        out.status.success(),
        "docker failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The output of `docker compose ls -a --format json`.
fn parse(text: &str) -> Vec<Project> {
    let list: Vec<Value> = serde_json::from_str(text.trim()).unwrap_or_default();
    list.iter()
        .filter_map(|v| {
            let name = v["Name"].as_str()?.to_owned();
            let files = v["ConfigFiles"]
                .as_str()
                .unwrap_or_default()
                .split(',')
                .filter(|f| f.starts_with('/'))
                .map(str::to_owned)
                .collect();
            Some(Project {
                can_roll_back: Path::new(STATE).join(&name).join("before.json").is_file(),
                status: v["Status"].as_str().unwrap_or_default().to_owned(),
                name,
                files,
            })
        })
        .collect()
}

pub fn list() -> Result<Vec<Project>> {
    Ok(parse(&docker(&[
        "compose", "ls", "-a", "--format", "json",
    ])?))
}

fn find(name: &str) -> Result<Project> {
    list()?
        .into_iter()
        .find(|p| p.name == name)
        .with_context(|| format!("there is no compose project {name}"))
}

impl Project {
    fn file(&self) -> Result<PathBuf> {
        let first = self
            .files
            .first()
            .context("Docker does not say where its file is")?;
        let path = PathBuf::from(first);
        ensure!(path.is_file(), "{first} is not there");
        Ok(path)
    }

    /// Runs `docker compose` for this project, with `replace` in place of its first file.
    fn compose(&self, replace: Option<&Path>, args: &[&str]) -> Result<String> {
        let file = self.file()?;
        let folder = file
            .parent()
            .context("no folder")?
            .to_string_lossy()
            .into_owned();
        let mut all = vec![
            "compose".to_owned(),
            "-p".to_owned(),
            self.name.clone(),
            "--project-directory".to_owned(),
            folder,
        ];
        for (i, f) in self.files.iter().enumerate() {
            let used = match replace {
                Some(other) if i == 0 => other.to_string_lossy().into_owned(),
                _ => f.clone(),
            };
            all.extend(["-f".to_owned(), used]);
        }
        all.extend(args.iter().map(|a| (*a).to_owned()));
        docker(&all.iter().map(String::as_str).collect::<Vec<_>>())
    }

    fn containers(&self) -> Result<Vec<String>> {
        Ok(self
            .compose(None, &["ps", "-a", "-q"])?
            .split_whitespace()
            .map(str::to_owned)
            .collect())
    }

    fn inspect(&self, format: &str) -> Result<String> {
        let ids = self.containers()?;
        if ids.is_empty() {
            return Ok(String::new());
        }
        let mut args = vec!["inspect", "-f", format];
        args.extend(ids.iter().map(String::as_str));
        docker(&args)
    }

    /// Notes the file and images of now, so that they can be brought back.
    fn remember(&self) -> Result<()> {
        let images = self
            .inspect("{{.Config.Image}} {{.Image}}")?
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        let before = Before {
            file: fs::read_to_string(self.file()?)?,
            images,
        };
        let folder = Path::new(STATE).join(&self.name);
        fs::create_dir_all(&folder)?;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
        fs::write(folder.join("before.json"), serde_json::to_vec(&before)?)?;
        Ok(())
    }

    fn go_back(&self) -> Result<()> {
        let kept = Path::new(STATE).join(&self.name).join("before.json");
        let before: Before =
            serde_json::from_slice(&fs::read(kept).context("there is nothing to go back to")?)?;
        fs::write(self.file()?, before.file)?;
        for (reference, id) in &before.images {
            // A reference pinned by digest is brought back by the file itself.
            if !reference.contains('@') {
                docker(&["tag", id, reference])?;
            }
        }
        self.compose(None, &["up", "-d", "--no-build", "--pull", "never"])?;
        Ok(())
    }
}

/// Lines of `name status exit-code health restarts`: what is wrong, and whether to wait more.
fn judge(text: &str) -> (Vec<String>, bool) {
    let mut wrong = Vec::new();
    let mut starting = false;
    for line in text.lines() {
        let f: Vec<&str> = line.split('|').collect();
        let [name, status, code, health, restarts] = f[..] else {
            continue;
        };
        let name = name.trim_start_matches('/');
        if status == "restarting" || restarts != "0" {
            wrong.push(format!("{name} keeps restarting"));
        } else if (status == "exited" && code != "0") || status == "dead" {
            wrong.push(format!("{name} stopped with code {code}"));
        } else if health == "unhealthy" {
            wrong.push(format!("{name} is unhealthy"));
        }
        starting |= health == "starting" || status == "created";
    }
    (wrong, starting)
}

const WATCHED: &str = "{{.Name}}|{{.State.Status}}|{{.State.ExitCode}}|\
    {{if .State.Health}}{{.State.Health.Status}}{{end}}|{{.RestartCount}}";

/// Watches the containers for at least fifteen seconds, and up to two minutes while their
/// health checks have not answered.
fn settle(project: &Project) -> Result<Vec<String>> {
    for round in 1..=40 {
        sleep(Duration::from_secs(3));
        let (wrong, starting) = judge(&project.inspect(WATCHED)?);
        if !wrong.is_empty() || (round >= 5 && !starting) {
            return Ok(wrong);
        }
    }
    Ok(Vec::new())
}

fn up(project: &Project, args: &[&str]) -> Result<String> {
    let mut all = vec!["up", "-d"];
    all.extend(args);
    let failed = match project.compose(None, &all) {
        Ok(_) => settle(project)?,
        Err(e) => vec![e.to_string()],
    };
    if failed.is_empty() {
        return Ok(format!("{} is running.", project.name));
    }
    let why = failed.join("; ");
    match project.go_back() {
        Ok(()) => bail!("It did not come up ({why}). What ran before has been put back."),
        Err(e) => bail!("It did not come up ({why}), and going back failed too: {e}"),
    }
}

pub fn show(name: &str) -> Result<String> {
    let file = find(name)?.file()?;
    let size = fs::metadata(&file)?.len();
    ensure!(size <= LARGEST as u64, "The file is too large to edit here");
    Ok(fs::read_to_string(file)?)
}

/// Writes the file after `docker compose` has accepted it. Containers are not touched.
pub fn save(name: &str, content: &str) -> Result<String> {
    ensure!(
        !content.trim().is_empty() && content.len() <= LARGEST,
        "The file is empty or too large"
    );
    let project = find(name)?;
    let file = project.file()?;
    // Beside the real one, so that .env and relative paths are found.
    let trial = file.with_extension("tunewright-check.yml");
    fs::write(&trial, content)?;
    fs::set_permissions(&trial, fs::Permissions::from_mode(0o600))?;
    let checked = project.compose(Some(&trial), &["config", "-q"]);
    fs::remove_file(&trial)?;
    checked.context("Docker Compose does not accept the file; nothing was changed")?;
    project.remember()?;
    fs::write(&file, content)?;
    Ok("Saved. Press Apply to start the containers with it.".to_owned())
}

/// Starts what the file says; goes back when it does not come up.
pub fn apply(name: &str) -> Result<String> {
    let project = find(name)?;
    // After a save, what ran before is already noted, with the old file.
    if !Path::new(STATE).join(name).join("before.json").is_file() {
        project.remember()?;
    }
    up(&project, &[])
}

/// Takes newer images and starts them; goes back when they do not come up.
pub fn update(name: &str) -> Result<String> {
    let project = find(name)?;
    project.remember()?;
    project.compose(None, &["pull", "--ignore-buildable"])?;
    up(&project, &[])
}

pub fn restart(name: &str) -> Result<String> {
    find(name)?.compose(None, &["restart"])?;
    Ok(format!("{name} was restarted."))
}

pub fn roll_back(name: &str) -> Result<String> {
    find(name)?.go_back()?;
    Ok(format!("{name} runs what it ran before."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_are_read() {
        let found = parse(
            r#"[{"Name":"shop","Status":"running(2)","ConfigFiles":"/srv/shop/compose.yml,/srv/shop/extra.yml"}]"#,
        );
        assert_eq!(found[0].files.len(), 2);
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn a_container_that_does_not_come_up_is_seen() {
        let good = "/a|running|0||0\n/b|exited|0||0\n/c|running|0|healthy|0\n";
        assert_eq!(judge(good), (Vec::new(), false));
        let (wrong, _) = judge("/a|exited|1||0\n/b|running|0|unhealthy|0\n/c|running|0||3\n");
        assert_eq!(wrong.len(), 3);
        assert!(judge("/a|running|0|starting|0\n").1);
    }
}
