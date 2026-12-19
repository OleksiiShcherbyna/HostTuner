//! Commands with machine-readable output, used by the `htc` client over SSH. Changes keep the
//! same rule as everywhere else: the consent word is read from standard input.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    io::{Read, Seek, Write},
    path::Path,
};
use tw_engine::{audit, fixes, network_guard::SystemdFixGuard, ops, scan_host, software, updates};

#[derive(clap::Args)]
#[group(required = true, multiple = false)]
pub struct Selection {
    /// Every waiting update.
    #[arg(long)]
    all: bool,
    /// Only the packages with a security update.
    #[arg(long)]
    security: bool,
    /// Only this package; may be repeated.
    #[arg(long)]
    package: Vec<String>,
}

#[derive(clap::Subcommand)]
pub enum UpdatesAction {
    /// Waiting updates according to the package lists on disk.
    List {
        #[arg(long)]
        json: bool,
    },
    /// CVE numbers of the waiting security updates, most pressing first. Changes nothing.
    Cve {
        #[arg(long)]
        json: bool,
    },
    /// Renew the signing key of a repository apt can no longer check (word KEY).
    FixKeys,
    /// `apt-get update`: fetch the package lists, change no package.
    Refresh {
        /// Report progress as `@progress SHARE TEXT` lines.
        #[arg(long)]
        progress: bool,
    },
    /// What an upgrade would install. Changes nothing.
    Preview {
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        json: bool,
    },
    /// Upgrade after the word UPGRADE. Nothing is removed and nothing is rebooted.
    Apply {
        #[command(flatten)]
        selection: Selection,
        /// First read one line, `[["name","old","new"],...]`, and refuse unless apt would
        /// install exactly that.
        #[arg(long)]
        expect_stdin: bool,
        /// Report progress as `@progress SHARE TEXT` lines.
        #[arg(long)]
        progress: bool,
    },
}

#[derive(clap::Subcommand)]
pub enum ProgramsAction {
    /// The catalogue of common tools as this server offers it, with what is installed.
    List {
        #[arg(long)]
        json: bool,
    },
    /// What installing these programs would do. Changes nothing.
    Preview {
        #[arg(required = true)]
        names: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// What removing these programs, with the dependencies nothing else needs, would do.
    /// Changes nothing.
    PreviewRemove {
        #[arg(required = true)]
        names: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Remove installed programs from the catalogue and their settings after the word REMOVE.
    Remove {
        #[arg(required = true)]
        names: Vec<String>,
        /// First read the previewed packages as `[["name","old",""],...]` and refuse unless
        /// that is still what would be removed.
        #[arg(long)]
        expect_stdin: bool,
        #[arg(long)]
        progress: bool,
    },
    /// Install programs from the catalogue after the word INSTALL. Nothing is removed.
    Install {
        #[arg(required = true)]
        names: Vec<String>,
        /// First read two lines, the previewed packages as `[["name","old","new"],...]` and
        /// the repositories as `["pin",...]`, and refuse unless both are still right.
        #[arg(long)]
        expect_stdin: bool,
        /// Report progress as `@progress SHARE TEXT` lines.
        #[arg(long)]
        progress: bool,
    },
}

#[derive(clap::Subcommand)]
pub enum ServicesAction {
    /// Services still running old code.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Restart services after the word RESTART.
    Restart {
        #[arg(required = true)]
        names: Vec<String>,
    },
}

#[derive(clap::Subcommand)]
pub enum DockerAction {
    /// Every container with its state and numbers.
    List {
        #[arg(long)]
        json: bool,
    },
    /// What images, volumes and the build cache take (slow to count).
    Usage,
    /// The end of one container's log.
    Logs {
        name: String,
        #[arg(long, default_value_t = 200)]
        tail: u32,
    },
    /// Start one container after the word START.
    Start { name: String },
    /// Stop one container after the word STOP.
    Stop { name: String },
    /// Restart one container after the word RESTART.
    Restart { name: String },
    /// What removing one container would take with it (reads only).
    Plan {
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Remove one container, after the word REMOVE; with its own volumes and image on request.
    Remove {
        name: String,
        #[arg(long)]
        volumes: bool,
        #[arg(long)]
        image: bool,
    },
}

pub fn docker_command(action: DockerAction) -> Result<()> {
    use tw_engine::docker;
    match action {
        DockerAction::Usage => print_json(&json!(docker::usage())),
        DockerAction::List { json } => match docker::list() {
            Ok(items) if json => print_json(&json!({"items": items, "error": null})),
            Ok(items) => {
                for i in items {
                    println!("{}\t{}\t{}", i.name, i.state, i.image);
                }
            }
            // Not installed is an answer, not a failure of the client.
            Err(e) if json => print_json(&json!({"items": [], "error": format!("{e:#}")})),
            Err(e) => return Err(e),
        },
        DockerAction::Logs { name, tail } => print!("{}", docker::logs(&name, tail)?),
        DockerAction::Start { name } => change_container("start", "START", &name)?,
        DockerAction::Stop { name } => change_container("stop", "STOP", &name)?,
        DockerAction::Restart { name } => change_container("restart", "RESTART", &name)?,
        DockerAction::Plan { name, json } => {
            let plan = docker::plan(&name)?;
            if json {
                print_json(&json!({
                    "plan": plan,
                    "volumes": plan.own_volumes(),
                    "image_removable": plan.image_removable(),
                }));
            } else {
                println!("{plan:#?}");
            }
        }
        DockerAction::Remove {
            name,
            volumes,
            image,
        } => {
            let plan = docker::plan(&name)?;
            println!("Remove container {name}.");
            if volumes {
                for m in plan.own_volumes() {
                    println!("Delete volume {} (its data is lost)", m.name);
                }
            }
            if image && plan.image_removable() {
                println!("Delete image {}", plan.image);
            }
            ask(&mut std::io::stdout(), "Type REMOVE:", "REMOVE")?;
            for line in docker::remove(&name, volumes, image)? {
                println!("{line}");
            }
        }
    }
    Ok(())
}

/// One container, named by the person, after the typed word.
fn change_container(verb: &str, word: &str, name: &str) -> Result<()> {
    anyhow::ensure!(
        tw_engine::docker::valid_name(name),
        "Unexpected container name"
    );
    ask(
        &mut std::io::stdout(),
        &format!("{verb} container {name}? Type {word}:"),
        word,
    )?;
    tw_engine::docker::act(verb, name)?;
    println!("{name}: {verb} done.");
    Ok(())
}

pub fn logs_command(priority: &str, since: &str, lines: u32, unit: Option<&str>) -> Result<()> {
    let list = tw_engine::journal::read(priority, since, lines, unit)?;
    print_json(&json!({
        "priority": priority, "since": since, "unit": unit.unwrap_or_default(), "lines": list,
    }));
    Ok(())
}

pub fn nettool_command(
    tool: &str,
    target: &str,
    port: Option<u16>,
    record: &str,
    seconds: u32,
    reverse: bool,
) -> Result<()> {
    let outcome = tw_engine::nettools::run_tool(tool, target, port, record, seconds, reverse)?;
    print_json(&serde_json::to_value(outcome)?);
    Ok(())
}

pub fn access_command() {
    print_json(&serde_json::to_value(tw_engine::access::read()).unwrap_or(Value::Null));
}

/// Asks for the word, then does the one thing.
fn confirmed(word: &str, what: &str, act: impl FnOnce() -> Result<String>) -> Result<()> {
    crate::require_root()?;
    ask(
        &mut std::io::stdout(),
        &format!("{what} Type {word}:"),
        word,
    )?;
    println!("{}", act()?);
    Ok(())
}

#[derive(clap::Subcommand)]
pub enum RotateAction {
    /// Logs over 50 MB and whether anything rotates them.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Rotate this log daily (word ROTATE).
    Add { path: String },
    /// Take back the rule HostTuner wrote for this log (word UNDO).
    Remove { path: String },
}

pub fn rotate_command(action: RotateAction) -> Result<()> {
    use tw_engine::logrotate;
    match action {
        RotateAction::List { json } => {
            let logs = logrotate::scan();
            if json {
                print_json(&json!(logs));
            } else {
                for l in logs {
                    let by = l.covered_by.as_deref().unwrap_or("nothing rotates it");
                    println!("{} {} ({by})", l.bytes, l.path);
                }
            }
            Ok(())
        }
        RotateAction::Add { path } => confirmed("ROTATE", &format!("Rotate {path} daily?"), || {
            logrotate::set_up(&path)
        }),
        RotateAction::Remove { path } => {
            confirmed("UNDO", &format!("Remove the rule for {path}?"), || {
                logrotate::undo(&path)
            })
        }
    }
}

#[derive(clap::Subcommand)]
pub enum BackupAction {
    /// What is backed up, when next, and the archives there are.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Archive these folders every night (word BACKUP).
    Setup {
        #[arg(long, required = true)]
        path: Vec<String>,
        #[arg(long, default_value_t = 7)]
        keep: u32,
        /// Dump PostgreSQL and MySQL databases into each archive.
        #[arg(long)]
        databases: bool,
        /// Send a copy to ssh://user@host/folder or s3://endpoint/bucket/folder. For S3 the
        /// keys, as access-key:secret-key, are the first line of standard input.
        #[arg(long, default_value = "")]
        to: String,
    },
    /// Make an archive now.
    Run,
    /// Unpack the newest archive to a temporary folder and count what came out.
    Verify,
    /// Unpack an archive into a folder of its own; nothing is overwritten (word RESTORE).
    Restore { name: String },
    /// Delete an archive, or a folder an unpack made (word DELETE).
    Delete { name: String },
    /// Stop the nightly run; the archives stay (word BACKUP).
    Off,
}

#[derive(clap::Subcommand)]
pub enum ComposeAction {
    /// The projects Docker knows of.
    List {
        #[arg(long)]
        json: bool,
    },
    /// The file of a project.
    Show { name: String },
    /// Replace the file (word SAVE). The first line of standard input is {"content": "..."}.
    Save { name: String },
    /// Start what the file says (word APPLY); what ran before comes back if it fails.
    Apply { name: String },
    /// Pull newer images and start them (word UPDATE); goes back if they fail.
    Update { name: String },
    /// Restart every container of a project (word RESTART).
    Restart { name: String },
    /// Put back the file and images of before the last change (word BACK).
    Back { name: String },
}

pub fn compose_command(action: ComposeAction) -> Result<()> {
    use tw_engine::compose;
    crate::require_root()?;
    match action {
        ComposeAction::List { json } => {
            let projects = compose::list()?;
            if json {
                print_json(&json!({"projects": projects}));
            } else {
                for p in projects {
                    println!("{} {} {}", p.name, p.status, p.files.join(","));
                }
            }
            Ok(())
        }
        ComposeAction::Show { name } => {
            print!("{}", compose::show(&name)?);
            Ok(())
        }
        ComposeAction::Save { name } => {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            let sent: serde_json::Value = serde_json::from_str(&line)?;
            let content = sent["content"].as_str().unwrap_or_default().to_owned();
            confirmed("SAVE", &format!("Replace the file of {name}?"), || {
                compose::save(&name, &content)
            })
        }
        ComposeAction::Apply { name } => {
            confirmed("APPLY", &format!("Start {name} as its file says?"), || {
                compose::apply(&name)
            })
        }
        ComposeAction::Update { name } => {
            confirmed("UPDATE", &format!("Pull newer images for {name}?"), || {
                compose::update(&name)
            })
        }
        ComposeAction::Restart { name } => {
            confirmed("RESTART", &format!("Restart {name}?"), || {
                compose::restart(&name)
            })
        }
        ComposeAction::Back { name } => {
            confirmed("BACK", &format!("Put {name} back as it was?"), || {
                compose::roll_back(&name)
            })
        }
    }
}

#[derive(clap::Subcommand)]
pub enum WebAction {
    /// The sites of Nginx and Caddy and the certificates.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Renew one certificate (word RENEW).
    Renew {
        name: String,
        /// Even when more than thirty days are left.
        #[arg(long)]
        force: bool,
    },
    /// Add a site to Nginx (word SITE). `to` is http://host:port or a folder.
    Add {
        domain: String,
        to: String,
        /// Get a certificate from Let's Encrypt for this address, accepting its terms.
        #[arg(long, default_value = "")]
        email: String,
    },
    /// Remove a site made here (word SITE).
    Remove { domain: String },
}

pub fn web_command(action: WebAction) -> Result<()> {
    use tw_engine::web;
    crate::require_root()?;
    match action {
        WebAction::List { json } => {
            let report = web::report();
            if json {
                print_json(&json!(report));
            } else {
                for s in &report.sites {
                    println!("{} {} -> {}", s.server, s.domains.join(" "), s.target);
                }
                for c in &report.certs {
                    println!("certificate {}: {} days", c.name, c.days_left);
                }
            }
            Ok(())
        }
        WebAction::Renew { name, force } => confirmed(
            "RENEW",
            &format!("Renew the certificate of {name}?"),
            || web::renew(&name, force),
        ),
        WebAction::Add { domain, to, email } => {
            confirmed("SITE", &format!("Serve {domain} from {to}?"), || {
                web::add(&domain, &to, &email)
            })
        }
        WebAction::Remove { domain } => {
            confirmed("SITE", &format!("Stop serving {domain}?"), || {
                web::remove(&domain)
            })
        }
    }
}

/// The reboot waits a few seconds, so that the answer still gets back.
pub fn reboot_command() -> Result<()> {
    crate::require_root()?;
    confirmed("REBOOT", "Restart this server now?", || {
        let done = std::process::Command::new("systemd-run")
            .args(["--on-active=5", "systemctl", "reboot"])
            .output()?;
        anyhow::ensure!(
            done.status.success(),
            "The restart could not be scheduled: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        );
        Ok("The server restarts in a few seconds.".to_owned())
    })
}

#[derive(clap::Subcommand)]
pub enum SystemAction {
    /// The busiest processes and the listening ports.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Ask a process to end, after the word STOP. The name must match the number.
    Stop { pid: u32, name: String },
}

pub fn system_command(action: SystemAction) -> Result<()> {
    use tw_engine::procs;
    crate::require_root()?;
    match action {
        SystemAction::List { json } => {
            let report = procs::report()?;
            if json {
                print_json(&json!(report));
            } else {
                for p in &report.ports {
                    let reach = if p.open { "open" } else { "local" };
                    println!(
                        "{:>5} {:4} {reach:5} {} {}",
                        p.port, p.protocol, p.address, p.process
                    );
                }
                for p in &report.processes {
                    println!(
                        "{:>7} {:>5.1}% {:>6} MB {}",
                        p.pid,
                        p.cpu,
                        p.memory >> 20,
                        p.name
                    );
                }
            }
            Ok(())
        }
        SystemAction::Stop { pid, name } => {
            confirmed("STOP", &format!("Stop {name} ({pid})?"), || {
                procs::stop(pid, &name)
            })
        }
    }
}

pub fn exec_command() -> Result<()> {
    crate::require_root()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    confirmed("RUN", "Run this command as root?", || {
        tw_engine::exec::run(&line)
    })
}

#[derive(clap::Subcommand)]
pub enum ScheduleAction {
    /// systemd timers and cron jobs.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Start the service of a timer now (word RUN).
    Run { unit: String },
    /// Switch a timer off (word TIMER).
    Off { unit: String },
    /// Switch a timer on (word TIMER).
    On { unit: String },
    /// Read one line of JSON (name, schedule, user, command) and add it as a cron job (word JOB).
    Add,
    /// Remove a cron job made here (word JOB).
    Remove { name: String },
}

pub fn schedule_command(action: ScheduleAction) -> Result<()> {
    use tw_engine::schedule;
    crate::require_root()?;
    match action {
        ScheduleAction::List { json } => {
            let report = schedule::report();
            if json {
                print_json(&json!(report));
            } else {
                for t in &report.timers {
                    println!("{} next: {} last: {}", t.unit, t.next, t.last);
                }
                for j in &report.jobs {
                    println!("{} {} {}", j.schedule, j.user, j.command);
                }
            }
            Ok(())
        }
        ScheduleAction::Run { unit } => confirmed("RUN", &format!("Run {unit} now?"), || {
            schedule::run_now(&unit)
        }),
        ScheduleAction::Off { unit } => confirmed("TIMER", &format!("Switch {unit} off?"), || {
            schedule::switch(&unit, false)
        }),
        ScheduleAction::On { unit } => confirmed("TIMER", &format!("Switch {unit} on?"), || {
            schedule::switch(&unit, true)
        }),
        ScheduleAction::Add => {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            confirmed("JOB", "Add this job to cron?", || schedule::add(&line))
        }
        ScheduleAction::Remove { name } => {
            confirmed("JOB", &format!("Remove the job {name}?"), || {
                schedule::remove(&name)
            })
        }
    }
}

#[derive(clap::Subcommand)]
pub enum AlertsAction {
    /// What is watched and where messages go. The token is never shown.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Read the settings as one line of JSON, then ask for the word ALERTS.
    Set,
    /// Send a test message.
    Test,
    /// Stop watching, after the word ALERTS.
    Off,
    /// One round of checks; this is what the timer runs.
    Watch,
}

pub fn alerts_command(action: AlertsAction) -> Result<()> {
    use tw_engine::alerts;
    crate::require_root()?;
    match action {
        AlertsAction::Status { json } => {
            let status = alerts::status();
            if json {
                print_json(&json!(status));
            } else {
                println!("{}", serde_json::to_string_pretty(&status)?);
            }
            Ok(())
        }
        AlertsAction::Set => {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            confirmed("ALERTS", "Turn alerts on with these settings?", || {
                alerts::set(&line)
            })
        }
        AlertsAction::Test => {
            println!("{}", alerts::test()?);
            Ok(())
        }
        AlertsAction::Off => confirmed("ALERTS", "Stop the alerts?", alerts::off),
        AlertsAction::Watch => {
            println!("{}", alerts::watch()?);
            Ok(())
        }
    }
}

pub fn backup_command(action: BackupAction) -> Result<()> {
    use tw_engine::backup;
    match action {
        BackupAction::Status { json } => {
            crate::require_root()?;
            let status = backup::status();
            if json {
                print_json(&json!(status));
            } else {
                println!("Folders: {}", status.paths.join(", "));
                println!(
                    "Nightly: {}",
                    if status.timer_active { "on" } else { "off" }
                );
                for a in status.archives {
                    println!("{} {}", a.name, a.bytes);
                }
            }
            Ok(())
        }
        BackupAction::Setup {
            path,
            keep,
            databases,
            to,
        } => {
            let mut secret = String::new();
            if to.starts_with("s3://") {
                std::io::stdin().read_line(&mut secret)?;
            }
            let question = format!("Archive {} every night, keeping {keep}?", path.join(", "));
            confirmed("BACKUP", &question, || {
                backup::set_up(&path, keep, databases, &to, &secret)
            })
        }
        BackupAction::Run => {
            crate::require_root()?;
            println!("{}", backup::run()?);
            Ok(())
        }
        BackupAction::Verify => {
            crate::require_root()?;
            println!("{}", backup::verify()?);
            Ok(())
        }
        BackupAction::Restore { name } => confirmed(
            "RESTORE",
            &format!("Unpack {name} into a new folder?"),
            || backup::restore(&name),
        ),
        BackupAction::Delete { name } => confirmed(
            "DELETE",
            &format!("Delete {name}? It cannot be brought back."),
            || backup::delete(&name),
        ),
        BackupAction::Off => confirmed("BACKUP", "Turn the nightly backup off?", backup::remove),
    }
}

pub fn tree_command(path: &str) -> Result<()> {
    print_json(&json!(tw_engine::disktree::list(path)?));
    Ok(())
}

pub fn delete_command(path: &str) -> Result<()> {
    anyhow::ensure!(
        tw_engine::disktree::allowed(path),
        "{path} is not a place to remove things from"
    );
    confirmed("DELETE", &format!("Delete {path} for good?"), || {
        tw_engine::disktree::remove(path)
    })
}

#[derive(clap::Subcommand)]
pub enum FilesAction {
    /// What a folder holds.
    List {
        #[arg(default_value = "/")]
        path: String,
        #[arg(long)]
        json: bool,
    },
    /// The beginning of a text file.
    View {
        path: String,
        #[arg(long)]
        json: bool,
    },
    /// A file, or several things packed as `.tar.gz`, as base64 for the window to save.
    Get {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// New contents of a text file from a base64 line on the input (word SAVE).
    Save { path: String },
    /// Creates a file from a base64 line on the input (word UPLOAD).
    Put { path: String },
    /// A new folder (word CREATE).
    Mkdir { path: String },
    /// Move or rename; the last path is where to (word MOVE).
    Move {
        #[arg(required = true, num_args = 2..)]
        paths: Vec<String>,
    },
    /// Copy; the last path is where to (word COPY).
    Copy {
        #[arg(required = true, num_args = 2..)]
        paths: Vec<String>,
    },
    /// Delete for good (word DELETE).
    Delete {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Permissions as three digits (word CHANGE).
    Mode { path: String, mode: String },
    /// Owner as `user` or `user:group` (word CHANGE).
    Owner { path: String, owner: String },
}

pub fn files_command(action: FilesAction) -> Result<()> {
    use tw_engine::files;
    match action {
        FilesAction::List { path, json } => {
            crate::require_root()?;
            let found = files::list(&path)?;
            if json {
                print_json(&json!(found));
            } else {
                for e in found.entries {
                    println!(
                        "{} {:>12} {}:{} {}{}",
                        e.mode,
                        e.size,
                        e.owner,
                        e.group,
                        e.name,
                        if e.folder { "/" } else { "" }
                    );
                }
            }
        }
        FilesAction::View { path, json } => {
            crate::require_root()?;
            let found = files::view(&path)?;
            if json {
                print_json(&json!(found));
            } else if found.binary {
                println!("Not a text file, {} bytes.", found.size);
            } else {
                print!("{}", found.text);
            }
        }
        FilesAction::Get { paths } => {
            crate::require_root()?;
            let single = match paths.as_slice() {
                [one] if std::path::Path::new(one).is_file() => Some(one),
                _ => None,
            };
            let (name, data) = match single {
                Some(path) => (
                    path.rsplit('/').next().unwrap_or_default().to_owned(),
                    files::read(path)?,
                ),
                None => files::pack(&paths)?,
            };
            print_json(&json!({ "name": name, "data": files::encode(&data) }));
        }
        FilesAction::Save { path } => {
            crate::require_root()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            let content = files::decode(&line)?;
            confirmed("SAVE", &format!("Save {path}?"), || {
                files::save(&path, &content)
            })?;
        }
        FilesAction::Put { path } => {
            crate::require_root()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            let content = files::decode(&line)?;
            confirmed("UPLOAD", &format!("Create {path}?"), || {
                files::put(&path, &content)
            })?;
        }
        FilesAction::Mkdir { path } => {
            confirmed("CREATE", &format!("Create the folder {path}?"), || {
                files::make_folder(&path)
            })?;
        }
        FilesAction::Move { paths } => transfer_files(&paths, false)?,
        FilesAction::Copy { paths } => transfer_files(&paths, true)?,
        FilesAction::Delete { paths } => {
            let what = match paths.as_slice() {
                [one] => one.clone(),
                _ => format!("{} things", paths.len()),
            };
            confirmed("DELETE", &format!("Delete {what} for good?"), || {
                let done = paths
                    .iter()
                    .map(|p| files::delete(p))
                    .collect::<Result<Vec<_>>>()?;
                Ok(done.join("\n"))
            })?;
        }
        FilesAction::Mode { path, mode } => {
            confirmed("CHANGE", &format!("Set {path} to {mode}?"), || {
                files::set_mode(&path, &mode)
            })?;
        }
        FilesAction::Owner { path, owner } => {
            confirmed("CHANGE", &format!("Give {path} to {owner}?"), || {
                files::set_owner(&path, &owner)
            })?;
        }
    }
    Ok(())
}

/// The last path is the destination; with several sources it has to be a folder.
fn transfer_files(paths: &[String], copy: bool) -> Result<()> {
    let (to, sources) = paths.split_last().context("Where to?")?;
    anyhow::ensure!(
        sources.len() == 1 || std::path::Path::new(to).is_dir(),
        "{to} is not a folder"
    );
    let (word, verb) = if copy {
        ("COPY", "Copy")
    } else {
        ("MOVE", "Move")
    };
    let what = match sources {
        [one] => one.clone(),
        _ => format!("{} things", sources.len()),
    };
    confirmed(word, &format!("{verb} {what} to {to}?"), || {
        let done = sources
            .iter()
            .map(|from| tw_engine::files::transfer(from, to, copy))
            .collect::<Result<Vec<_>>>()?;
        Ok(done.join("\n"))
    })
}

#[derive(clap::Subcommand)]
pub enum ServiceAction {
    /// Every service, the failed and running first.
    List {
        #[arg(long)]
        json: bool,
    },
    /// The last lines one wrote.
    Log { name: String },
    /// After the word START.
    Start { name: String },
    /// After the word STOP. SSH and the network are never stopped.
    Stop { name: String },
    /// After the word RESTART.
    Restart { name: String },
    /// Start at boot, after the word ENABLE.
    Enable { name: String },
    /// Do not start at boot, after the word DISABLE.
    Disable { name: String },
}

pub fn service_command(action: ServiceAction) -> Result<()> {
    use tw_engine::services;
    let (verb, word, name) = match action {
        ServiceAction::List { json } => {
            let list = services::list()?;
            if json {
                print_json(&json!(list));
            } else {
                for s in list {
                    println!("{:<44} {:<9} {:<8} {}", s.name, s.sub, s.boot, s.about);
                }
            }
            return Ok(());
        }
        ServiceAction::Log { name } => {
            for line in services::log(&name)? {
                println!("{line}");
            }
            return Ok(());
        }
        ServiceAction::Start { name } => ("start", "START", name),
        ServiceAction::Stop { name } => ("stop", "STOP", name),
        ServiceAction::Restart { name } => ("restart", "RESTART", name),
        ServiceAction::Enable { name } => ("enable", "ENABLE", name),
        ServiceAction::Disable { name } => ("disable", "DISABLE", name),
    };
    confirmed(word, &format!("{verb} {name}?"), || {
        services::control(verb, &name)?;
        Ok(format!("{name}: {verb} done."))
    })
}

#[derive(clap::Subcommand)]
pub enum AccountAction {
    /// Who there is, their groups and keys.
    List {
        #[arg(long)]
        json: bool,
    },
    /// A new person who enters with an SSH key (word ADD).
    Add {
        name: String,
        /// The public key, one line, in quotes.
        #[arg(long)]
        key: String,
        #[arg(long)]
        sudo: bool,
    },
    /// Another key for a person (word ADD).
    Key { name: String, key: String },
    /// Put a person in a group, or take out with --remove (word CHANGE).
    Group {
        name: String,
        group: String,
        #[arg(long)]
        remove: bool,
    },
    /// Take one key away from a person, by its SHA256 fingerprint (word REMOVE).
    RemoveKey { name: String, fingerprint: String },
    /// Delete a person (word REMOVE); with --home their folder goes too, packed first.
    Remove {
        name: String,
        #[arg(long)]
        home: bool,
    },
    /// Switch an account off (word LOCK), or on again with --unlock. Nothing is deleted.
    Lock {
        name: String,
        #[arg(long)]
        unlock: bool,
    },
    /// Who may read and write a folder under /var/www, /srv, /opt or /home (word CHANGE).
    Perms {
        path: String,
        #[arg(long)]
        owner: String,
        #[arg(long)]
        group: String,
        /// private (owner only), team (owner and group), public (everyone reads)
        #[arg(long)]
        access: String,
    },
}

pub fn account_command(action: AccountAction) -> Result<()> {
    use tw_engine::accounts;
    match action {
        AccountAction::List { json } => {
            let found = accounts::read()?;
            if json {
                print_json(&json!(found));
            } else {
                for u in found.users {
                    println!(
                        "{:<20} keys: {:<3} {}{}",
                        u.name,
                        u.keys,
                        u.groups.join(", "),
                        if u.locked { "  (switched off)" } else { "" }
                    );
                }
            }
            Ok(())
        }
        AccountAction::Add { name, key, sudo } => {
            let rights = if sudo {
                " with sudo (full control)"
            } else {
                ""
            };
            confirmed("ADD", &format!("Create {name}{rights}?"), || {
                accounts::add(&name, sudo, &key)?;
                Ok(format!("{name} was created and can enter with that key."))
            })
        }
        AccountAction::Key { name, key } => {
            confirmed("ADD", &format!("Let this key enter as {name}?"), || {
                accounts::add_key(&name, &key)?;
                Ok(format!("The key was added to {name}."))
            })
        }
        AccountAction::Group {
            name,
            group,
            remove,
        } => {
            let question = if remove {
                format!("Take {name} out of {group}?")
            } else {
                format!("Put {name} in {group}?")
            };
            confirmed("CHANGE", &question, || {
                accounts::set_group(&name, &group, !remove)?;
                Ok(format!("Done. It counts from the next login of {name}."))
            })
        }
        AccountAction::RemoveKey { name, fingerprint } => confirmed(
            "REMOVE",
            &format!("Take the key {fingerprint} away from {name}?"),
            || accounts::remove_key(&name, &fingerprint),
        ),
        AccountAction::Remove { name, home } => confirmed(
            "REMOVE",
            &format!(
                "Delete {name}{}?",
                if home { " and their folder" } else { "" }
            ),
            || accounts::remove_user(&name, home),
        ),
        AccountAction::Lock { name, unlock } => {
            let (word, question) = if unlock {
                ("UNLOCK", format!("Switch {name} on again?"))
            } else {
                ("LOCK", format!("Switch {name} off? Nothing is deleted."))
            };
            confirmed(word, &question, || {
                accounts::set_locked(&name, !unlock)?;
                Ok("Done.".to_owned())
            })
        }
        AccountAction::Perms {
            path,
            owner,
            group,
            access,
        } => confirmed(
            "CHANGE",
            &format!("Give {path} and everything in it to {owner}:{group}, access {access}?"),
            || {
                accounts::set_access(&path, &owner, &group, &access)?;
                Ok("Done.".to_owned())
            },
        ),
    }
}

pub fn health_command(json: bool) {
    let broken = tw_engine::health::read();
    if json {
        print_json(&json!(broken));
    } else if broken.is_empty() {
        println!("Nothing has failed.");
    } else {
        for b in broken {
            println!("{} {}: {}", b.kind, b.name, b.state);
            for line in b.log {
                println!("    {line}");
            }
        }
    }
}

pub fn compliance_fix(id: &str, undo: bool) -> Result<()> {
    use tw_engine::cisfix;
    anyhow::ensure!(cisfix::known(id), "There is no fix `{id}`");
    let root = Path::new("/");
    if undo {
        confirmed("UNDO", &format!("Undo {id}?"), || cisfix::undo(root, id))
    } else {
        confirmed("FIX", &format!("Apply {id}?"), || cisfix::apply(root, id))
    }
}

pub fn compliance_command(json: bool) {
    let report = tw_engine::compliance::run(Path::new("/"));
    if json {
        print_json(&serde_json::to_value(&report).unwrap_or(Value::Null));
    } else {
        print!("{}", tw_engine::compliance::markdown(&report));
    }
}

pub fn firewall_command(action: &str, port: u16, proto: &str) -> Result<()> {
    crate::require_root()?;
    let args = tw_engine::access::firewall_args(action, port, proto, tw_engine::access::ssh_port())
        .map_err(anyhow::Error::msg)?;
    ask(
        &mut std::io::stdout(),
        &format!("ufw {}? Type FIREWALL:", args.join(" ")),
        "FIREWALL",
    )?;
    println!("{}", tw_engine::access::firewall_rule(&args)?);
    Ok(())
}

pub fn disk_command(folders: bool) {
    print_json(&serde_json::to_value(tw_engine::diskspace::read(folders)).unwrap_or(Value::Null));
}

pub fn clean_command(what: &[String]) -> Result<()> {
    anyhow::ensure!(
        what.iter()
            .all(|w| tw_engine::cleanup::CLEANUPS.contains(&w.as_str())),
        "Unknown cleanup"
    );
    crate::require_root()?;
    ask(
        &mut std::io::stdout(),
        &format!("Clean {}? Type CLEAN:", what.join(", ")),
        "CLEAN",
    )?;
    println!("{}", tw_engine::cleanup::clean(what)?);
    Ok(())
}

pub fn metrics_command() {
    print_json(&serde_json::to_value(tw_engine::metrics::read()).unwrap_or(Value::Null));
}

/// Asks on `prompts` and reads one line from standard input.
fn ask(prompts: &mut dyn Write, prompt: &str, word: &str) -> Result<()> {
    writeln!(prompts, "{prompt}")?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    anyhow::ensure!(
        answer.trim() == word,
        "Confirmation did not match; no changes made"
    );
    Ok(())
}

fn print_json(value: &Value) {
    println!("{value}");
}

/// What the client shows while a check runs. Standard output keeps the one result.
fn step(name: &str) {
    eprintln!("@step {name}");
}

/// A part of the result that is ready before the rest.
fn partial(value: &Value) {
    eprintln!("@partial {value}");
}

/// Everything a first look at a server needs, in one read-only run.
pub fn overview() -> Result<()> {
    crate::require_root()?;
    let root = Path::new("/");
    step("system");
    let scan = scan_host();
    partial(&json!({ "scan": scan }));
    step("updates");
    let (packages, updates_error) = match updates::available() {
        Ok(list) => (Some(list), Value::Null),
        Err(e) => (None, json!(format!("{e:#}"))),
    };
    let security = packages.as_deref().map(audit::security_count);
    let reboot = updates::reboot_required();
    partial(&json!({
        "update_count": packages.as_ref().map(Vec::len),
        "security_count": security,
        "reboot_required": reboot,
    }));
    step("security");
    let items = audit::audit(
        &scan,
        &audit::gather_counted(root, &mut |_| {}, &mut || security),
    );
    let score = audit::score(&items);
    partial(&json!({ "audit": items, "score": score }));
    step("services");
    let certs = tw_engine::certs::scan(root);
    let history = ops::history(root);
    // `null` when needrestart is not installed.
    let services = ops::services_to_restart().ok();
    print_json(&json!({
        "scan": scan,
        "audit": items,
        "score": score,
        "updates": packages,
        "updates_error": updates_error,
        "reboot_required": reboot,
        "history": history,
        "services": services,
        "certs": certs,
        "failed": tw_engine::health::names(),
    }));
    Ok(())
}

fn chosen(selection: Selection) -> Result<updates::Action> {
    if selection.all {
        return Ok(updates::Action::All);
    }
    let names = if selection.security {
        updates::available()?
            .into_iter()
            .filter(|p| p.security)
            .map(|p| p.name)
            .collect()
    } else {
        selection.package
    };
    anyhow::ensure!(!names.is_empty(), "There is no package to upgrade");
    Ok(updates::Action::Only(names))
}

/// Takes the finished lines out of `pending`, without apt's progress lines for programs.
fn readable(pending: &mut Vec<u8>, last: bool) -> Vec<u8> {
    let end = if last {
        pending.len()
    } else {
        pending
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1)
    };
    pending
        .drain(..end)
        .collect::<Vec<u8>>()
        .split_inclusive(|b| *b == b'\n')
        .filter(|line| !line.starts_with(b"pmstatus:") && !line.starts_with(b"dlstatus:"))
        .flatten()
        .copied()
        .collect()
}

/// `@progress 0.420 Unpacking mc`, when apt has said how far it is.
fn progress_line(log: &[u8]) -> Option<String> {
    let (share, text) = updates::progress(&String::from_utf8_lossy(log))?;
    Some(format!("@progress {share:.3} {}", text.trim()))
}

/// Shows apt's log while it runs. apt has its own session, so a lost connection ends this
/// program but not the upgrade.
fn follow(action: &updates::Action, progress: bool) -> Result<()> {
    let mut running = updates::start(action)?;
    println!("Log: {}", running.log.display());
    let mut log = std::fs::File::open(&running.log)?;
    let mut position = 0;
    // An unfinished last line waits for its end.
    let mut pending = Vec::new();
    let mut everything = Vec::new();
    let mut reported = None;
    loop {
        let status = running.child.try_wait()?;
        log.seek(std::io::SeekFrom::Start(position))?;
        let mut new = Vec::new();
        let read = log.read_to_end(&mut new)?;
        position += read as u64;
        pending.extend_from_slice(&new);
        std::io::stdout().write_all(&readable(&mut pending, status.is_some()))?;
        if progress && read > 0 {
            everything.extend_from_slice(&new);
            // Only whole lines: half a number would be read as another number.
            let whole = everything
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |i| i + 1);
            let line = progress_line(&everything[..whole]);
            if line != reported
                && let Some(line) = &line
            {
                println!("{line}");
                reported = Some(line.clone());
            }
        }
        std::io::stdout().flush()?;
        if let Some(status) = status {
            anyhow::ensure!(
                status.success(),
                "apt failed; the full log is {}\n{}",
                running.log.display(),
                updates::tail(&running.log, 14)
            );
            if *action == updates::Action::Refresh {
                let text = std::fs::read_to_string(&running.log).unwrap_or_default();
                let unread = updates::unread_repositories(&text);
                // The last line is what the window shows.
                if unread.is_empty() {
                    println!("The package lists are up to date.");
                } else {
                    if unread.iter().any(|u| u.contains("signing key")) {
                        println!("Renew it with: sudo ht updates fix-keys");
                        println!("Updated, except for {}", unread.join("; "));
                    }
                }
            }
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// Name, installed version (empty for a new dependency) and new version.
type Expected = Vec<(String, String, String)>;

fn read_expected() -> Result<Expected> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    serde_json::from_str(line.trim()).context("the expected list of updates could not be read")
}

/// The order apt names the packages in does not matter.
fn same_plan(plan: &[updates::Package], mut expected: Expected) -> bool {
    let mut found: Expected = plan
        .iter()
        .map(|p| (p.name.clone(), p.old.clone(), p.new.clone()))
        .collect();
    found.sort();
    expected.sort();
    found == expected
}

pub fn updates_command(action: UpdatesAction) -> Result<()> {
    match action {
        UpdatesAction::List { json } => {
            let packages = updates::available()?;
            if json {
                print_json(&json!({
                    "packages": packages,
                    "reboot_required": updates::reboot_required(),
                }));
            } else {
                for p in &packages {
                    let mark = if p.security { "  (security)" } else { "" };
                    println!("{} {} -> {}{mark}", p.name, p.old, p.new);
                }
                println!("{} update(s) waiting.", packages.len());
            }
        }
        UpdatesAction::Cve { json } => {
            let found = tw_engine::cve::prioritize()?;
            if json {
                print_json(&json!(found));
            } else {
                if !found.catalogue && !found.advisories.is_empty() {
                    println!("The list of exploited vulnerabilities could not be downloaded.");
                }
                for a in &found.advisories {
                    let note = if a.unread {
                        "changelog not read".to_owned()
                    } else {
                        format!("{} CVE, urgency {}", a.cves.len(), a.urgency)
                    };
                    println!("{} ({}): {note}", a.source, a.packages.join(", "));
                    if !a.exploited.is_empty() {
                        println!("  used in attacks: {}", a.exploited.join(", "));
                    }
                }
                println!("{} source package(s).", found.advisories.len());
            }
        }
        UpdatesAction::FixKeys => confirmed(
            "KEY",
            "Fetch the new signing keys from their makers and replace the old ones?",
            tw_engine::repokeys::repair,
        )?,
        UpdatesAction::Refresh { progress } => {
            crate::require_root()?;
            follow(&updates::Action::Refresh, progress)?;
        }
        UpdatesAction::Preview { selection, json } => {
            let plan = updates::simulate(&chosen(selection)?)?;
            if json {
                print_json(&json!(plan));
            } else {
                for p in &plan {
                    println!("{} {} -> {}", p.name, p.old, p.new);
                }
                println!("{} package(s) would change.", plan.len());
            }
        }
        UpdatesAction::Apply {
            selection,
            expect_stdin,
            progress,
        } => {
            crate::require_root()?;
            let expected = expect_stdin.then(read_expected).transpose()?;
            let action = chosen(selection)?;
            let plan = updates::simulate(&action)?;
            if let Some(expected) = expected {
                anyhow::ensure!(
                    same_plan(&plan, expected),
                    "The list of updates changed since the preview; nothing was upgraded. Preview it again."
                );
            }
            if plan.is_empty() {
                println!("apt would not change anything.");
                return Ok(());
            }
            for p in &plan {
                println!("{} {} -> {}", p.name, p.old, p.new);
            }
            ask(
                &mut std::io::stdout(),
                &format!(
                    "{} package(s) will change. An upgrade cannot be rolled back. Type UPGRADE:",
                    plan.len()
                ),
                "UPGRADE",
            )?;
            follow(&action, progress)?;
            println!("Done.");
            if updates::reboot_required() {
                println!("A reboot is required. HostTuner never reboots by itself.");
            }
        }
    }
    Ok(())
}

/// What of a selection this server can install. The same selection is sent to several servers,
/// so some of it may be there already or not be offered by their release.
#[derive(Debug, Default, PartialEq, Eq)]
struct Chosen {
    install: Vec<String>,
    installed: Vec<String>,
    /// Of those, what apt or snap can take off: the package of that name, or the one the
    /// program came from (`docker-ce` for `docker.io`).
    removable: Vec<String>,
    /// Files and folders of programs put there by hand under /usr/local.
    files: Vec<String>,
    unavailable: Vec<String>,
}

/// Only names from the catalogue are ever installed.
fn choose(catalog: &[software::Entry], names: &[String]) -> Chosen {
    let mut chosen = Chosen::default();
    let mut seen = std::collections::BTreeSet::new();
    for name in names.iter().filter(|n| seen.insert(n.as_str())) {
        let list = match catalog.iter().find(|e| e.name == name) {
            Some(entry) if entry.installed => {
                match &entry.method {
                    _ if entry.managed => chosen.removable.push(name.clone()),
                    software::Method::Apt(package) => chosen.removable.push(package.clone()),
                    software::Method::Snap(snap) => chosen.removable.push(snap.clone()),
                    software::Method::Files(files) => chosen.files.extend(files.iter().cloned()),
                    _ => {}
                }
                &mut chosen.installed
            }
            Some(_) => &mut chosen.install,
            None => &mut chosen.unavailable,
        };
        list.push(name.clone());
    }
    chosen
}

/// Everything about a repository that decides what it may install.
fn pin(vendor: &software::Vendor) -> String {
    format!("{} {} {}", vendor.url, vendor.source, vendor.key_url)
}

struct Preview {
    chosen: Chosen,
    plan: Vec<updates::Package>,
    repositories: Vec<&'static software::Vendor>,
}

fn preview_programs(names: &[String]) -> Result<Preview> {
    let chosen = choose(&software::catalog()?, names);
    let (plan, repositories) = if chosen.install.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        (
            updates::simulate(&updates::Action::Install(chosen.install.clone()))?,
            software::needed(&chosen.install),
        )
    };
    Ok(Preview {
        chosen,
        plan,
        repositories,
    })
}

/// What a removal would take with it. Only installed programs of the catalogue are asked for.
/// The second list is the files of hand-made installs, which are not packages.
fn preview_removal(names: &[String]) -> Result<(Vec<String>, Vec<String>, Vec<updates::Package>)> {
    let chosen = choose(&software::catalog()?, names);
    anyhow::ensure!(
        !chosen.installed.is_empty(),
        "None of these programs is installed"
    );
    anyhow::ensure!(
        !chosen.removable.is_empty() || !chosen.files.is_empty(),
        "HostTuner could not tell how these programs were installed, so it leaves them alone"
    );
    let plan = if chosen.removable.is_empty() {
        Vec::new()
    } else {
        updates::simulate(&updates::Action::Remove(chosen.removable.clone()))?
    };
    let protected = updates::protected_in(&plan);
    anyhow::ensure!(
        protected.is_empty(),
        "Refused: removing this would also remove {}, which the system or your way in needs",
        protected.join(", ")
    );
    Ok((chosen.removable, chosen.files, plan))
}

/// Deletes the files of a hand-made install; only what the catalogue lookup named, and only
/// under /usr/local.
fn delete_files(files: &[String]) -> Result<()> {
    for file in files {
        let path = std::path::Path::new(file);
        anyhow::ensure!(
            path.starts_with("/usr/local/") && !file.contains(".."),
            "Refused to delete {file}"
        );
        let meta = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
        println!("Deleted {file}");
    }
    Ok(())
}

fn describe(preview: &Preview) {
    for p in &preview.plan {
        if p.old.is_empty() {
            println!("{} {}", p.name, p.new);
        } else {
            println!("{} {} -> {}", p.name, p.old, p.new);
        }
    }
    for name in preview
        .chosen
        .install
        .iter()
        .filter(|n| software::is_snap(n))
    {
        println!("{name} is the maker's official snap with full access to the system (classic).");
    }
    for vendor in &preview.repositories {
        println!(
            "First connects the {} repository {}",
            vendor.name, vendor.url
        );
    }
    if !preview.chosen.installed.is_empty() {
        println!("Already installed: {}", preview.chosen.installed.join(", "));
    }
    if !preview.chosen.unavailable.is_empty() {
        println!(
            "Not offered here: {}",
            preview.chosen.unavailable.join(", ")
        );
    }
}

pub fn programs_command(action: ProgramsAction) -> Result<()> {
    match action {
        ProgramsAction::List { json } => {
            let list = software::catalog()?;
            if json {
                print_json(&json!(list));
            } else {
                for e in list {
                    let mark = if e.installed { "installed" } else { "" };
                    println!("{:<22} {:<10} {}", e.name, mark, e.about);
                }
            }
        }
        ProgramsAction::Preview { names, json } => {
            let preview = preview_programs(&names)?;
            if json {
                let repositories: Vec<Value> = preview
                    .repositories
                    .iter()
                    .map(|v| json!({"name": v.name, "url": v.url, "pin": pin(v)}))
                    .collect();
                let snaps: Vec<&String> = preview
                    .chosen
                    .install
                    .iter()
                    .filter(|n| software::is_snap(n))
                    .collect();
                print_json(&json!({
                    "names": preview.chosen.install,
                    "installed": preview.chosen.installed,
                    "unavailable": preview.chosen.unavailable,
                    "plan": preview.plan,
                    "repositories": repositories,
                    "snaps": snaps,
                }));
            } else {
                describe(&preview);
            }
        }
        ProgramsAction::PreviewRemove { names, json } => {
            let (asked, files, plan) = preview_removal(&names)?;
            // A file shows in the plan like a package: its path, with nothing before or after.
            let mut shown = plan;
            shown.extend(files.iter().map(|f| updates::Package {
                name: format!("delete {f}"),
                old: String::new(),
                new: String::new(),
                security: false,
            }));
            if json {
                print_json(&json!({ "names": asked, "plan": shown }));
            } else {
                for p in &shown {
                    println!("{} {}", p.name, p.old);
                }
            }
        }
        ProgramsAction::Remove {
            names,
            expect_stdin,
            progress,
        } => {
            crate::require_root()?;
            let expected = expect_stdin.then(read_expected).transpose()?;
            let (asked, files, plan) = preview_removal(&names)?;
            let mut shown = plan;
            shown.extend(files.iter().map(|f| updates::Package {
                name: format!("delete {f}"),
                old: String::new(),
                new: String::new(),
                security: false,
            }));
            if let Some(expected) = expected {
                anyhow::ensure!(
                    same_plan(&shown, expected),
                    "The plan changed since the preview; nothing was removed. Preview it again."
                );
            }
            for p in &shown {
                println!("{} {}", p.name, p.old);
            }
            ask(&mut std::io::stdout(), "Type REMOVE:", "REMOVE")?;
            if !asked.is_empty() {
                follow(&updates::Action::Remove(asked), progress)?;
            }
            delete_files(&files)?;
            println!("Removed.");
        }
        ProgramsAction::Install {
            names,
            expect_stdin,
            progress,
        } => {
            crate::require_root()?;
            let expected = expect_stdin
                .then(|| anyhow::Ok((read_expected()?, read_pins()?)))
                .transpose()?;
            let preview = preview_programs(&names)?;
            if let Some((plan, mut pins)) = expected {
                let mut now: Vec<String> = preview.repositories.iter().map(|v| pin(v)).collect();
                now.sort();
                pins.sort();
                anyhow::ensure!(
                    same_plan(&preview.plan, plan) && now == pins,
                    "The plan changed since the preview; nothing was installed. Preview it again."
                );
            }
            if preview.plan.is_empty() {
                println!("There is nothing to install.");
                return Ok(());
            }
            describe(&preview);
            ask(&mut std::io::stdout(), "Type INSTALL:", "INSTALL")?;
            follow(&updates::Action::Install(preview.chosen.install), progress)?;
            println!("Installed.");
        }
    }
    Ok(())
}

fn read_pins() -> Result<Vec<String>> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    serde_json::from_str(line.trim()).context("the expected repositories could not be read")
}

pub fn services_command(action: ServicesAction) -> Result<()> {
    match action {
        ServicesAction::List { json } => {
            crate::require_root()?;
            let (names, error) = match ops::services_to_restart() {
                Ok(names) => (names, None),
                Err(e) => (Vec::new(), Some(format!("{e:#}"))),
            };
            if json {
                let services: Vec<Value> = names
                    .iter()
                    .map(|n| json!({"name": n, "may_restart": ops::may_restart(n)}))
                    .collect();
                print_json(&json!({"services": services, "error": error}));
            } else {
                if let Some(error) = error {
                    anyhow::bail!(error);
                }
                for name in names {
                    println!("{name}");
                }
            }
        }
        ServicesAction::Restart { names } => {
            crate::require_root()?;
            // All names are checked before the first restart.
            for name in &names {
                anyhow::ensure!(ops::may_restart(name), "HostTuner does not restart {name}");
            }
            ask(
                &mut std::io::stdout(),
                &format!("Restart {}? Type RESTART:", names.join(", ")),
                "RESTART",
            )?;
            for name in &names {
                ops::restart_service(name)?;
                println!("{name} was restarted.");
            }
        }
    }
    Ok(())
}

pub fn fix_list_json() -> Result<()> {
    crate::require_root()?;
    let root = Path::new("/");
    let list: Vec<Value> = fixes::FIXES
        .iter()
        .map(|f| {
            let conditions = fixes::preconditions(root, f, &fixes::RealSsh);
            json!({
                "id": f.id,
                "title": f.title,
                "effect": f.effect,
                "risk": f.risk,
                "preview": fixes::preview(root, f.id, &fixes::RealSsh)
                    .unwrap_or_else(|e| format!("{e:#}")),
                "met": conditions.is_ok(),
                "applied": fixes::applied(root, f.id),
                "reason": conditions.err().map(|e| format!("{e:#}")),
            })
        })
        .collect();
    print_json(&json!(list));
    Ok(())
}

/// `ht fix apply ID --json`: the preview and questions go to the error stream, the result to
/// standard output.
pub fn fix_apply_json(id: &str) -> Result<()> {
    crate::require_root()?;
    let root = Path::new("/");
    let mut prompts = std::io::stderr();
    writeln!(prompts, "{}", fixes::preview(root, id, &fixes::RealSsh)?)?;
    ask(&mut prompts, "To confirm, type APPLY:", "APPLY")?;
    if id == "ssh-password-off" {
        ask(
            &mut prompts,
            "Passwords will stop working. Type KEY LOGIN OK only if you logged in with your SSH key from a separate session and it worked:",
            "KEY LOGIN OK",
        )?;
    }
    let tx = fixes::apply(root, id, true, &fixes::RealSsh, &SystemdFixGuard)
        .context("the fix was not applied")?;
    print_json(&json!({
        "id": tx,
        "needs_confirm": fixes::info(id)?.kind != fixes::FixKind::AutoUpdates,
        "confirm_seconds": fixes::CONFIRM_WINDOW,
    }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines_are_not_shown() {
        let mut pending = b"Get:1 x\ndlstatus:1:5:a\npmsta".to_vec();
        assert_eq!(readable(&mut pending, false), b"Get:1 x\n");
        pending.extend_from_slice(b"tus:curl:50:b\nDone");
        assert_eq!(readable(&mut pending, false), b"");
        assert_eq!(readable(&mut pending, true), b"Done");
    }

    #[test]
    fn only_catalogue_programs_that_are_missing_get_installed() {
        let entry = |name, installed| software::Entry {
            category: "c",
            name,
            about: "",
            installed,
            managed: installed,
            source: None,
            method: software::Method::None,
        };
        let catalog = [entry("mc", false), entry("htop", true)];
        let names: Vec<String> = ["mc", "htop", "evil", "mc"].map(String::from).to_vec();
        assert_eq!(
            choose(&catalog, &names),
            Chosen {
                install: vec!["mc".into()],
                installed: vec!["htop".into()],
                removable: vec!["htop".into()],
                files: Vec::new(),
                unavailable: vec!["evil".into()],
            }
        );
    }

    #[test]
    fn progress_is_reported_from_apts_status_lines() {
        assert_eq!(progress_line(b"Reading package lists...\n"), None);
        assert_eq!(
            progress_line(b"pmstatus:mc:50.0:Unpacking mc (amd64)\n").as_deref(),
            Some("@progress 0.500 Unpacking mc (amd64)")
        );
    }

    #[test]
    fn only_the_previewed_packages_and_versions_pass() {
        let plan = updates::parse_simulation(
            "Inst curl [1] (2 Ubuntu:24.04 [amd64])\nInst libnew (3 Ubuntu:24.04 [amd64])\n",
        );
        let list = |items: &[(&str, &str, &str)]| -> Expected {
            items
                .iter()
                .map(|(n, o, v)| ((*n).into(), (*o).into(), (*v).into()))
                .collect()
        };
        assert!(same_plan(
            &plan,
            list(&[("libnew", "", "3"), ("curl", "1", "2")])
        ));
        for other in [
            list(&[("curl", "1", "2")]),
            list(&[("curl", "1", "2.1"), ("libnew", "", "3")]),
            list(&[("curl", "0", "2"), ("libnew", "", "3")]),
            list(&[("curl", "1", "2"), ("libnew", "", "3"), ("extra", "", "1")]),
            list(&[]),
        ] {
            assert!(!same_plan(&plan, other.clone()), "{other:?}");
        }
    }
}

#[derive(clap::Subcommand)]
pub enum SwapAction {
    /// What swap there is and what size would suit.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Make a swap file of this many MiB and keep it across reboots (word SWAP).
    Create {
        #[arg(long)]
        mib: u64,
    },
    /// Remove the swap file HostTuner made (word SWAP).
    Remove,
}

pub fn swap_command(action: SwapAction) -> Result<()> {
    use tw_engine::swap;
    match action {
        SwapAction::Status { json } => {
            let s = swap::status();
            if json {
                print_json(&serde_json::to_value(&s).unwrap_or(Value::Null));
            } else {
                println!(
                    "Memory {} MiB, swappiness {:?}, areas: {}",
                    s.memory_mib,
                    s.swappiness,
                    s.areas.len()
                );
            }
            Ok(())
        }
        SwapAction::Create { mib } => {
            confirmed("SWAP", &format!("Make a swap file of {mib} MiB?"), || {
                swap::create(mib)
            })
        }
        SwapAction::Remove => confirmed("SWAP", "Remove the swap file?", swap::remove),
    }
}

#[derive(clap::Subcommand)]
pub enum Fail2banAction {
    /// Installed, running, who is banned.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Install fail2ban if needed and guard SSH (word GUARD).
    On,
    /// Remove the settings HostTuner wrote (word GUARD).
    Off,
    /// Let one address out (word GUARD).
    Unban { address: String },
}

pub fn fail2ban_command(action: Fail2banAction) -> Result<()> {
    use tw_engine::fail2ban;
    match action {
        Fail2banAction::Status { json } => {
            let s = fail2ban::status();
            if json {
                print_json(&serde_json::to_value(&s).unwrap_or(Value::Null));
            } else {
                println!(
                    "installed {}, running {}, banned now {}",
                    s.installed,
                    s.running,
                    s.banned.len()
                );
            }
            Ok(())
        }
        Fail2banAction::On => confirmed(
            "GUARD",
            "Install fail2ban if needed and guard SSH?",
            fail2ban::enable,
        ),
        Fail2banAction::Off => {
            confirmed("GUARD", "Remove the fail2ban settings?", fail2ban::disable)
        }
        Fail2banAction::Unban { address } => {
            confirmed("GUARD", &format!("Let {address} in again?"), || {
                fail2ban::unban(&address)
            })
        }
    }
}

#[derive(clap::Subcommand)]
pub enum AutoupdatesAction {
    /// Installed, on, a restart waiting.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Install unattended-upgrades if needed and switch the daily run on (word UPDATES).
    On,
    /// Remove the setting HostTuner wrote (word UPDATES).
    Off,
}

pub fn autoupdates_command(action: AutoupdatesAction) -> Result<()> {
    use tw_engine::autoupdates;
    match action {
        AutoupdatesAction::Status { json } => {
            let s = autoupdates::status();
            if json {
                print_json(&serde_json::to_value(&s).unwrap_or(Value::Null));
            } else {
                println!(
                    "installed {}, on {}, restart waiting {}",
                    s.installed, s.active, s.reboot_needed
                );
            }
            Ok(())
        }
        AutoupdatesAction::On => confirmed(
            "UPDATES",
            "Install security updates by themselves every day?",
            autoupdates::enable,
        ),
        AutoupdatesAction::Off => confirmed(
            "UPDATES",
            "Remove the automatic updates setting?",
            autoupdates::disable,
        ),
    }
}

#[derive(clap::Subcommand)]
pub enum ImagesAction {
    /// The images of the containers there are.
    List,
    /// Scan one image for serious known vulnerabilities (pulls the scanner the first time).
    Scan { image: String },
}

pub fn images_command(action: ImagesAction) -> Result<()> {
    use tw_engine::imgscan;
    match action {
        ImagesAction::List => {
            print_json(&serde_json::json!({"images": imgscan::images()?}));
            Ok(())
        }
        ImagesAction::Scan { image } => {
            print_json(&serde_json::to_value(imgscan::scan(&image)?).unwrap_or(Value::Null));
            Ok(())
        }
    }
}

#[derive(clap::Subcommand)]
pub enum TrendAction {
    /// Whether the timer runs and how much history there is.
    Status,
    /// Switch the timer on (word TREND).
    On,
    /// Switch the timer off; the collected file stays (word TREND).
    Off,
    /// One reading, for the timer.
    Sample,
    /// The history of the last hours, as JSON.
    Read {
        #[arg(long, default_value_t = 24)]
        hours: u64,
    },
}

pub fn trend_command(action: TrendAction) -> Result<()> {
    use tw_engine::trend;
    crate::require_root()?;
    match action {
        TrendAction::Status => {
            print_json(&serde_json::to_value(trend::status()).unwrap_or(Value::Null));
            Ok(())
        }
        TrendAction::On => confirmed(
            "TREND",
            "Keep a light reading of this server every minute?",
            trend::enable,
        ),
        TrendAction::Off => confirmed("TREND", "Stop the history?", trend::disable),
        TrendAction::Sample => {
            println!("{}", trend::sample()?);
            Ok(())
        }
        TrendAction::Read { hours } => {
            let events: Vec<_> = tw_engine::alerts::events(hours)
                .into_iter()
                .map(|(time, text)| json!({"time": time, "text": text}))
                .collect();
            print_json(&json!({"hours": hours, "points": trend::read(hours), "events": events}));
            Ok(())
        }
    }
}

#[derive(clap::Subcommand)]
pub enum DriftAction {
    /// What is different from the saved picture, as JSON.
    Status,
    /// Take the picture now: users, SSH keys, listening ports, services at boot (word BASELINE).
    Save,
}

pub fn drift_command(action: DriftAction) -> Result<()> {
    use tw_engine::drift;
    crate::require_root()?;
    match action {
        DriftAction::Status => {
            print_json(&serde_json::to_value(drift::report()).unwrap_or(Value::Null));
            Ok(())
        }
        DriftAction::Save => confirmed(
            "BASELINE",
            "Take a picture of this server to compare against later?",
            drift::save,
        ),
    }
}

#[derive(clap::Subcommand)]
pub enum WireguardAction {
    /// Installed, running, the devices and when each last connected (JSON).
    Status,
    /// Install the tools, make the keys and start the VPN (word VPN).
    Setup {
        /// The address devices connect to: the server's IP or name.
        #[arg(long)]
        endpoint: String,
        #[arg(long, default_value_t = tw_engine::wireguard::DEFAULT_PORT)]
        port: u16,
        #[arg(long, default_value = tw_engine::wireguard::DEFAULT_SUBNET)]
        subnet: String,
    },
    /// Add a device; the last line is its configuration as JSON (word VPN).
    Add {
        name: String,
        /// Send all of the device's traffic through this server.
        #[arg(long)]
        full_tunnel: bool,
        #[arg(long)]
        dns: Option<String>,
    },
    /// Remove a device (word VPN).
    Remove { name: String },
    /// Switch the VPN off and remove its settings and keys (word VPN).
    Off,
}

pub fn wireguard_command(action: WireguardAction) -> Result<()> {
    use tw_engine::wireguard as wg;
    match action {
        WireguardAction::Status => {
            print_json(&json!(wg::status()));
            Ok(())
        }
        WireguardAction::Setup {
            endpoint,
            port,
            subnet,
        } => confirmed(
            "VPN",
            &format!("Set up a VPN on {endpoint}:{port}, network {subnet}?"),
            || wg::setup(&endpoint, port, &subnet),
        ),
        WireguardAction::Add {
            name,
            full_tunnel,
            dns,
        } => confirmed("VPN", &format!("Add the device {name} to the VPN?"), || {
            let client = wg::add_peer(&name, full_tunnel, dns.as_deref())?;
            Ok(serde_json::to_string(&client)?)
        }),
        WireguardAction::Remove { name } => confirmed(
            "VPN",
            &format!("Remove the device {name} from the VPN?"),
            || wg::remove_peer(&name),
        ),
        WireguardAction::Off => {
            confirmed("VPN", "Switch the VPN off and delete its keys?", wg::off)
        }
    }
}

pub fn smart_command() -> Result<()> {
    crate::require_root()?;
    print_json(&json!(tw_engine::smart::report()));
    Ok(())
}

#[derive(clap::Subcommand)]
pub enum TotpAction {
    /// Is it on, for whom, and is the module installed.
    Status,
    /// Switch it on for one person (word TOTP); undone in five minutes unless confirmed from a new session.
    Enable { user: String },
    /// Switch it off (word UNDO).
    Disable,
}

pub fn totp_command(action: TotpAction) -> Result<()> {
    use tw_engine::{fixes::RealSsh, network_guard::SystemdFixGuard, totp};
    crate::require_root()?;
    let root = Path::new("/");
    match action {
        TotpAction::Status => print_json(&json!(totp::status(root))),
        TotpAction::Enable { user } => {
            totp::preconditions(root, &user, &RealSsh)?;
            ask(
                &mut std::io::stdout(),
                &format!(
                    "Ask {user} for a code after the key when they log in over SSH? Type TOTP:"
                ),
                "TOTP",
            )?;
            let done = totp::enable(root, &user, &RealSsh, &SystemdFixGuard, &totp::run_program)?;
            println!("Secret: {}", done.secret);
            println!("Add it to the authenticator app: {}", done.uri);
            println!(
                "Applied. Do NOT close this session yet.\nOpen a NEW terminal and log in as {user}: the key, then the code.\nIf that works, run within {} minutes: sudo ht fix confirm {}\nIf you do nothing, the change is undone automatically. Undo now: sudo ht totp disable",
                tw_engine::fixes::CONFIRM_WINDOW / 60,
                done.fix_id
            );
        }
        TotpAction::Disable => {
            ask(
                &mut std::io::stdout(),
                "Switch the code step off? Type UNDO:",
                "UNDO",
            )?;
            let id = totp::disable(root, &RealSsh, &SystemdFixGuard)?;
            println!("Undone ({id}). Logins use the key alone again.");
        }
    }
    Ok(())
}

pub fn netplan_command() -> Result<()> {
    crate::require_root()?;
    print_json(&json!({"files": tw_engine::netplan::read(Path::new("/"))}));
    Ok(())
}

pub fn hardware_command() -> Result<()> {
    crate::require_root()?;
    print_json(&json!(tw_engine::hardware::report()));
    Ok(())
}

pub fn databases_command() -> Result<()> {
    crate::require_root()?;
    print_json(&json!({"servers": tw_engine::databases::status()}));
    Ok(())
}
