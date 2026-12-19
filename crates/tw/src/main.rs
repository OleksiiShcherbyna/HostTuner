use anyhow::Context;
use clap::{Parser, Subcommand};
use tw_engine::{audit, build_plan, profiles, report, scan_host};

mod remote;

#[derive(Parser)]
#[command(
    name = "ht",
    version,
    about = "HostTuner — safe tuning for Linux servers"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    /// One read-only check of security, load and updates; with --notify it sends the result.
    Check {
        /// Send to Telegram or e-mail from /etc/hosttuner/notify.toml when something needs attention.
        #[arg(long)]
        notify: bool,
    },
    /// Run `ht check --notify` every day through a systemd timer: `on` or `off`.
    Schedule {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Messages to Telegram or e-mail when something goes wrong on this server (needs sudo).
    Alerts {
        #[command(subcommand)]
        action: remote::AlertsAction,
    },
    /// Run one command given as a line of JSON on standard input, after the word RUN (needs sudo).
    Exec,
    /// fail2ban for SSH: install and switch on, who is banned, let one out (needs sudo).
    Fail2ban {
        #[command(subcommand)]
        action: remote::Fail2banAction,
    },
    /// Automatic security updates: install the package and switch them on, or take our setting away (needs sudo).
    Autoupdates {
        #[command(subcommand)]
        action: remote::AutoupdatesAction,
    },
    /// Vulnerabilities of container images: list them, scan one (needs sudo and Docker).
    Images {
        #[command(subcommand)]
        action: remote::ImagesAction,
    },
    /// A history for days: a timer takes a light reading a minute (needs sudo).
    Trend {
        #[command(subcommand)]
        action: remote::TrendAction,
    },
    /// What changed since a picture of the server was taken on purpose (needs sudo).
    Drift {
        #[command(subcommand)]
        action: remote::DriftAction,
    },
    /// PostgreSQL and MySQL/MariaDB: running, version, sizes, connections (needs sudo).
    Databases,
    /// Temperatures, fans, video cards and what each container takes (JSON).
    Hardware,
    /// The network settings of netplan, read only (JSON).
    Netplan,
    /// A second step for SSH logins of one person: their key, then a code from an app (needs sudo).
    Totp {
        #[command(subcommand)]
        action: remote::TotpAction,
    },
    /// A WireGuard VPN: status, set it up, add or remove a device, switch it off (needs sudo).
    Wireguard {
        #[command(subcommand)]
        action: remote::WireguardAction,
    },
    /// Health of each physical disk from SMART (JSON).
    Smart,
    /// Swap: what there is, make a swap file, remove it (needs sudo).
    Swap {
        #[command(subcommand)]
        action: remote::SwapAction,
    },
    /// Timers and cron jobs: list, run now, switch off or on, add a job (needs sudo).
    Timers {
        #[command(subcommand)]
        action: remote::ScheduleAction,
    },
    /// What uses the processor and memory, and what listens on the network (needs sudo).
    System {
        #[command(subcommand)]
        action: remote::SystemAction,
    },
    /// Docker Compose projects: their file, restart, update with a way back (needs sudo).
    Compose {
        #[command(subcommand)]
        action: remote::ComposeAction,
    },
    /// Websites of this server and their certificates (needs sudo).
    Web {
        #[command(subcommand)]
        action: remote::WebAction,
    },
    /// Restart the server itself, after the word REBOOT.
    Reboot,
    /// Read-only advice about running Docker containers.
    Containers {
        #[arg(long)]
        json: bool,
    },
    /// What HostTuner changed here and how to undo it (needs sudo).
    History {
        #[arg(long)]
        json: bool,
    },
    /// Everything a first look needs as JSON: scan, audit, updates, history (needs sudo).
    Overview {
        #[arg(long, required = true)]
        json: bool,
    },
    /// Package updates: list, preview, apply.
    Updates {
        #[command(subcommand)]
        action: remote::UpdatesAction,
    },
    /// Install common tools from a catalogue, including their makers' repositories.
    Programs {
        #[command(subcommand)]
        action: remote::ProgramsAction,
    },
    /// Docker containers: list, log, start, stop, restart one.
    Docker {
        #[command(subcommand)]
        action: remote::DockerAction,
    },
    /// The end of the system journal as JSON.
    Logs {
        #[arg(long, required = true)]
        json: bool,
        #[arg(long, default_value = "err")]
        priority: String,
        #[arg(long, default_value = "1d")]
        since: String,
        #[arg(long, default_value_t = 300)]
        lines: u32,
        #[arg(long)]
        unit: Option<String>,
    },
    /// A network tool run from this server (ping, dig, whois, trace, port, tls, http, iperf3).
    Nettool {
        #[arg(long, required = true)]
        json: bool,
        tool: String,
        target: String,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long, default_value = "A")]
        record: String,
        #[arg(long, default_value_t = 5)]
        seconds: u32,
        #[arg(long)]
        reverse: bool,
    },
    /// Who can log in and how: accounts, SSH keys, SSH settings, failures, the firewall.
    Access {
        #[arg(long, required = true)]
        json: bool,
    },
    /// Baseline check: a selection of common CIS recommendations. Changes nothing.
    Compliance {
        #[arg(long)]
        json: bool,
        /// Apply one fix that can be undone, by its ID from --json (word FIX).
        #[arg(long, conflicts_with = "undo")]
        fix: Option<String>,
        /// Put back what a fix changed (word UNDO).
        #[arg(long)]
        undo: Option<String>,
    },
    /// Large logs, and daily rotation for those that nothing rotates.
    Logrotate {
        #[command(subcommand)]
        action: remote::RotateAction,
    },
    /// Nightly archives of chosen folders on this server, with a check and a restore.
    Backup {
        #[command(subcommand)]
        action: remote::BackupAction,
    },
    /// System services: list, last lines, start, stop, restart, on or off at boot.
    Service {
        #[command(subcommand)]
        action: remote::ServiceAction,
    },
    /// People on the server: add, keys, groups, switch off, access to folders.
    Account {
        #[command(subcommand)]
        action: remote::AccountAction,
    },
    /// The sizes inside one folder, largest first, as JSON.
    Tree {
        path: String,
    },
    /// Delete one file or folder of data (never system files), after the word DELETE.
    Delete {
        path: String,
    },
    /// Browse and change files: list, view, get, put, mkdir, move, copy, delete, mode, owner.
    Files {
        #[command(subcommand)]
        action: remote::FilesAction,
    },
    /// Failed services and containers that are not well, with their last lines.
    Health {
        #[arg(long)]
        json: bool,
    },
    /// Change one firewall rule (ufw) after the word FIREWALL; the SSH port is never closed.
    Firewall {
        /// allow, deny or delete
        action: String,
        port: u16,
        #[arg(long, default_value = "tcp")]
        proto: String,
    },
    /// Where the disk space went and what can be cleaned.
    Disk {
        #[arg(long, required = true)]
        json: bool,
        /// Also walk through the big folders (slow on a busy disk).
        #[arg(long)]
        folders: bool,
    },
    /// Remove caches, leftovers and old logs, one kind or several, after the word CLEAN.
    /// `ht disk --json` lists the kinds that have something to remove.
    Clean {
        #[arg(required = true)]
        what: Vec<String>,
    },
    /// One reading of the server's counters (CPU, memory, disk, network) as JSON.
    Metrics {
        #[arg(long, required = true)]
        json: bool,
    },
    /// Services that need a restart after an upgrade.
    Services {
        #[command(subcommand)]
        action: remote::ServicesAction,
    },
    Scan {
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
    Plan {
        #[arg(default_value = "common")]
        profile: String,
        /// Also list exactly which files each change would touch, and the lines to pin the plan.
        #[arg(long)]
        dry_run: bool,
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
    /// Work with profile files.
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    Audit {
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
        /// Exit with code 2 when the audit finds a problem, for scripts and CI.
        #[arg(long)]
        fail_on_problem: bool,
    },
    /// Read-only: find the bottleneck from two samples of the running system.
    Diagnose {
        /// Length of the sampling window.
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(1..=600))]
        seconds: u64,
        /// HOST:PORT to time TCP connections to.
        #[arg(long)]
        peer: Option<String>,
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
        /// Exit with code 2 when a problem is found, for scripts and CI.
        #[arg(long)]
        fail_on_problem: bool,
    },
    /// Read-only latency review: CPU isolation, interrupts, idle states, memory, network card, time.
    Latency {
        /// CPUs you want to dedicate to the program, for example 2-7. Default: an example split.
        #[arg(long)]
        isolate: Option<String>,
    },
    Bench {
        #[arg(long)]
        after: bool,
        /// Address of the approved iperf3 server.
        #[arg(long)]
        iperf_peer: Option<String>,
        /// Allow fio temporary files of 16 MiB.
        #[arg(long)]
        fio_scratch: bool,
        /// Built-in CPU test only.
        #[arg(long)]
        cpu_only: bool,
        /// Name of a prepared local PostgreSQL test database.
        #[arg(long)]
        pgbench_db: Option<String>,
        /// Address of a test page for GET requests.
        #[arg(long)]
        wrk_url: Option<String>,
        /// Local execution-client JSON-RPC port (127.0.0.1 only).
        #[arg(long)]
        node_rpc_port: Option<u16>,
        /// Local consensus-client beacon API port (127.0.0.1 only).
        #[arg(long)]
        node_beacon_port: Option<u16>,
        /// Directory on the node's data mount for a temporary fio write test.
        #[arg(long)]
        node_scratch_dir: Option<std::path::PathBuf>,
    },
    /// Full path: check, measure, plan, consent, apply, measure again, outcome.
    Run {
        #[arg(long)]
        profile: String,
        /// Address of the approved iperf3 server.
        #[arg(long)]
        iperf_peer: Option<String>,
        /// Built-in CPU test only.
        #[arg(long)]
        cpu_only: bool,
        /// Network the node runs on: testnet (default) or mainnet. Mainnet needs extra consent.
        #[arg(long, value_enum, default_value = "testnet")]
        network: Network,
        /// Local execution-client JSON-RPC port, for node profiles.
        #[arg(long)]
        node_rpc_port: Option<u16>,
        /// Local consensus-client beacon API port, for node profiles.
        #[arg(long)]
        node_beacon_port: Option<u16>,
        /// Directory on the node's data mount for a temporary fio write test.
        #[arg(long)]
        node_scratch_dir: Option<std::path::PathBuf>,
    },
    /// Read-only check of an Ethereum node host (clients, data disk, time, limits).
    Node {
        #[arg(long, value_enum, default_value = "testnet")]
        network: Network,
    },
    Report {
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
        /// One file (Markdown, or HTML if the output name ends in .html) with the server, security audit, plan, latency review and measurements.
        #[arg(long)]
        full: bool,
        /// Profile for the plan in the full report.
        #[arg(long, default_value = "common")]
        profile: String,
        /// File to write the full report to (default: standard output).
        #[arg(short, long)]
        output: Option<std::path::PathBuf>,
    },
    Apply {
        /// Profile name; not needed with --config.
        profile: Option<String>,
        /// TOML file with `profile`, `consent` and optionally `expect_plan`, for unattended runs.
        #[arg(short, long)]
        config: Option<std::path::PathBuf>,
        /// Consent word given on the command line instead of typing it: APPLY, WITH REBOOT.
        #[arg(long)]
        consent: Vec<String>,
        /// Show exactly what would change and stop.
        #[arg(long)]
        dry_run: bool,
        /// A line of the reviewed plan (see `ht plan --dry-run`); the plan must match them all.
        #[arg(long)]
        expect: Vec<String>,
        /// Print only the change ID, as JSON.
        #[arg(long)]
        json: bool,
    },
    Rollback {
        #[arg(default_value = "latest")]
        transaction: String,
        /// Undo just this setting (a key such as vm.swappiness, or a rule ID).
        #[arg(long)]
        only: Option<String>,
    },
    Confirm {
        transaction: String,
    },
    #[command(hide = true)]
    RollbackGuard {
        transaction: String,
    },
    /// Security fixes, one at a time, each with a preview and an automatic undo.
    Fix {
        #[command(subcommand)]
        action: FixAction,
    },
    /// Custom kernel workflow: build elsewhere, install beside the old kernel, try once, then decide.
    Kernel {
        #[command(subcommand)]
        action: KernelAction,
    },
    #[command(hide = true)]
    FixGuard {
        id: String,
    },
}
#[derive(Subcommand)]
enum KernelAction {
    /// Read-only checks before anything else, and what automatic fallback cannot cover.
    Check,
    /// Show the kernel configuration template for a profile.
    Template { profile: String },
    /// Write a build script for a SEPARATE machine.
    BuildScript {
        profile: String,
        #[arg(long)]
        kernel: String,
        /// Your own name for the kernel instead of the template's (small letters, digits, dashes).
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "build-kernel.sh")]
        out: std::path::PathBuf,
    },
    /// Build the kernel here, in the background at the lowest priority (word BUILD KERNEL).
    Build {
        profile: String,
        #[arg(long)]
        kernel: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// How the background build goes.
    BuildStatus {
        #[arg(long)]
        json: bool,
    },
    /// Stop the background build.
    BuildStop,
    /// Everything about the kernel for the window, as JSON.
    State,
    /// Measure on the OLD kernel, before the candidate runs.
    Baseline {
        #[arg(long)]
        cpu_only: bool,
    },
    /// After the measurement: make the candidate the default if it is better, otherwise keep the old one.
    Decide,
    /// Remove the candidate's packages (word REMOVE KERNEL).
    Remove { release: String },
    /// Copy this server's kernel config to a file for the build machine.
    ExportConfig {
        #[arg(long, default_value = "target-kernel.config")]
        out: std::path::PathBuf,
    },
    /// Install a built package next to the current kernel. The default boot entry is not changed.
    Install {
        /// The package; without it the one the background build made.
        deb: Option<std::path::PathBuf>,
        /// You signed the kernel and enrolled your key for Secure Boot.
        #[arg(long)]
        secure_boot_signed: bool,
    },
    /// Boot the candidate once. You reboot yourself; the next boot only uses it.
    Trial { release: String },
    /// Measure on the candidate and compare with the baseline taken on the old kernel.
    Measure {
        #[arg(long)]
        cpu_only: bool,
        #[arg(long)]
        iperf_peer: Option<String>,
    },
    /// Make the candidate the default. Only after a good trial, a clean measurement and consent.
    Promote,
    /// Go back to the previous default kernel.
    Revert,
    /// Cancel a pending trial boot.
    Abandon,
    /// Where the candidate is in the process.
    Status,
}
#[derive(Subcommand)]
enum ProfileAction {
    /// Validate a profile file (or a built-in name) and show what it would do on this host.
    Check { file_or_name: String },
}

#[derive(Subcommand)]
enum FixAction {
    /// List the available fixes.
    List {
        /// Machine-readable output, with a preview of each fix (needs sudo).
        #[arg(long)]
        json: bool,
    },
    /// Show exactly what a fix would change. Changes nothing.
    Preview { id: String },
    /// Apply one fix. Undone automatically unless confirmed from a NEW session.
    Apply {
        id: String,
        /// Print the change ID as JSON; the preview goes to the error stream.
        #[arg(long)]
        json: bool,
    },
    /// Keep a fix. Run it from a NEW session so it proves you can still log in.
    Confirm { id: String },
    /// Undo a fix now.
    Rollback { id: String },
}
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Network {
    Testnet,
    Mainnet,
}
#[derive(Clone, clap::ValueEnum)]
enum Format {
    Text,
    Json,
    Markdown,
}

fn main() -> anyhow::Result<()> {
    // `ht audit | head` must end quietly instead of panicking on a closed pipe.
    // No code here writes to a child's stdin, so the default action is safe.
    // Restore the default SIGPIPE action so that `ht ... | head` ends quietly instead of panicking.
    #[cfg(unix)]
    // SAFETY: called once at start-up before any thread runs; it only resets a signal action.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = Cli::parse();
    // Folders that still have the former name of the program are moved once.
    tw_engine::migrate::old_folders();
    let Some(command) = cli.command else {
        return tw_engine::tui::run();
    };
    match command {
        Command::Overview { .. } => remote::overview()?,
        Command::Updates { action } => remote::updates_command(action)?,
        Command::Programs { action } => remote::programs_command(action)?,
        Command::Services { action } => remote::services_command(action)?,
        Command::Docker { action } => remote::docker_command(action)?,
        Command::Metrics { .. } => remote::metrics_command(),
        Command::Access { .. } => remote::access_command(),
        Command::Compliance { json, fix, undo } => match (fix, undo) {
            (Some(id), _) => remote::compliance_fix(&id, false)?,
            (_, Some(id)) => remote::compliance_fix(&id, true)?,
            _ => remote::compliance_command(json),
        },
        Command::Logrotate { action } => remote::rotate_command(action)?,
        Command::Backup { action } => remote::backup_command(action)?,
        Command::Alerts { action } => remote::alerts_command(action)?,
        Command::Exec => remote::exec_command()?,
        Command::Timers { action } => remote::schedule_command(action)?,
        Command::Fail2ban { action } => remote::fail2ban_command(action)?,
        Command::Autoupdates { action } => remote::autoupdates_command(action)?,
        Command::Images { action } => remote::images_command(action)?,
        Command::Trend { action } => remote::trend_command(action)?,
        Command::Drift { action } => remote::drift_command(action)?,
        Command::Databases => remote::databases_command()?,
        Command::Hardware => remote::hardware_command()?,
        Command::Netplan => remote::netplan_command()?,
        Command::Totp { action } => remote::totp_command(action)?,
        Command::Smart => remote::smart_command()?,
        Command::Wireguard { action } => remote::wireguard_command(action)?,
        Command::Swap { action } => remote::swap_command(action)?,
        Command::System { action } => remote::system_command(action)?,
        Command::Compose { action } => remote::compose_command(action)?,
        Command::Reboot => remote::reboot_command()?,
        Command::Web { action } => remote::web_command(action)?,
        Command::Tree { path } => remote::tree_command(&path)?,
        Command::Delete { path } => remote::delete_command(&path)?,
        Command::Files { action } => remote::files_command(action)?,
        Command::Health { json } => remote::health_command(json),
        Command::Service { action } => remote::service_command(action)?,
        Command::Account { action } => remote::account_command(action)?,
        Command::Firewall {
            action,
            port,
            proto,
        } => remote::firewall_command(&action, port, &proto)?,
        Command::Disk { folders, .. } => remote::disk_command(folders),
        Command::Clean { what } => remote::clean_command(&what)?,
        Command::Nettool {
            tool,
            target,
            port,
            record,
            seconds,
            reverse,
            ..
        } => remote::nettool_command(&tool, &target, port, &record, seconds, reverse)?,
        Command::Logs {
            priority,
            since,
            lines,
            unit,
            ..
        } => remote::logs_command(&priority, &since, lines, unit.as_deref())?,
        Command::Scan { json: true } => {
            println!("{}", serde_json::to_string_pretty(&scan_host())?);
        }
        Command::Scan { json: false } => {
            let s = scan_host();
            println!("{}", report::render_plan("scan", &s, &[]));
            println!(
                "CPU: {} ({})\nRAM: {} KiB\nDisks: {}\nInterfaces: {}\nRoutes: {}\nListening ports: {}\n",
                s.cpu_model.as_deref().unwrap_or("not determined"),
                s.cpu_count
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "?".into()),
                s.memory_total_kib
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "?".into()),
                s.disks.join(", "),
                s.interfaces.join(", "),
                s.routes.join(", "),
                s.listening_ports.join(", ")
            );
            if !s.listener_queues.is_empty() {
                println!(
                    "TCP backlog: {}",
                    s.listener_queues
                        .iter()
                        .map(|queue| queue.attribution())
                        .collect::<Vec<_>>()
                        .join("; ")
                );
            }
            println!(
                "Virtualization: {}\nsystemd services: {}\nFirewall: {}\nCPU protection: {}\nTCP overflows: {} in 500 ms (total since boot: {})\n",
                s.virtualization.as_deref().unwrap_or("not determined"),
                s.services
                    .as_ref()
                    .map(|services| format!("{} active: {}", services.len(), services.join(", ")))
                    .unwrap_or_else(|| "could not be read through systemd".into()),
                s.firewall.as_deref().unwrap_or("status unknown"),
                s.cpu_mitigations.as_deref().unwrap_or("data unavailable"),
                s.listen_overflow_delta
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "could not be measured".into()),
                s.listen_overflows
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "data unavailable".into()),
            );
        }
        Command::Plan {
            profile,
            dry_run,
            json,
        } => {
            let s = scan_host();
            let p = profiles::load(
                &profile,
                &[std::path::PathBuf::from("/etc/hosttuner/profiles")],
            )?;
            let plan = build_plan(&p, &s);
            if json {
                let baseline = tw_engine::bench::load_baseline(std::path::Path::new("/"))
                    .is_ok_and(|b| tw_engine::bench::matches_host(&b, &s));
                println!(
                    "{}",
                    serde_json::json!({
                        "profile": profile,
                        "title": p.title,
                        "items": plan,
                        "pins": tw_engine::unattended::plan_lines(&plan),
                        "text": report::render_profile(&p, &s, &plan),
                        "considered": report::considered(&p, &s, &plan),
                        "checks": report::observed(&p, &s),
                        "notes": report::notes(&profile, &s, &plan),
                        "supported_platform": s.supported_platform,
                        "virtualization": s.virtualization,
                        "baseline": baseline,
                    })
                );
                return Ok(());
            }
            print!("{}", report::render_profile(&p, &s, &plan));
            if dry_run {
                println!();
                print!("{}", tw_engine::unattended::render_dry_run(&plan));
            }
        }
        Command::Latency { isolate } => {
            use tw_engine::lowlat;
            let wanted = match isolate {
                Some(text) => {
                    let list = lowlat::parse_cpulist(&text);
                    anyhow::ensure!(!list.is_empty(), "--isolate needs a CPU list such as 2-7");
                    Some(list)
                }
                None => None,
            };
            let host = scan_host();
            let l = lowlat::gather(
                std::path::Path::new("/"),
                host.virtualization.is_some(),
                &lowlat::system_runner,
            );
            if let Some(list) = &wanted {
                lowlat::check_isolation(&l, list)?;
            }
            print!(
                "{}",
                lowlat::render(&l, &lowlat::findings(&l, wanted.as_deref()))
            );
        }
        Command::Profile {
            action: ProfileAction::Check { file_or_name },
        } => {
            let path = std::path::Path::new(&file_or_name);
            let profile = if path.is_file() {
                profiles::check_text(&std::fs::read_to_string(path)?)
                    .map_err(|e| anyhow::anyhow!("{} is not valid: {e:#}", path.display()))?
            } else {
                profiles::load(
                    &file_or_name,
                    &[std::path::PathBuf::from("/etc/hosttuner/profiles")],
                )?
            };
            print!("{}", profiles::explain(&profile, &scan_host()));
            println!("\nThe profile is valid.");
        }
        Command::Diagnose {
            seconds,
            peer,
            json,
            fail_on_problem,
        } => {
            let root = std::path::Path::new("/");
            let d = tw_engine::diagnose::run(root, seconds, peer.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&d)?);
            } else {
                print!("{}", d.render());
            }
            if fail_on_problem && d.has_problem() {
                std::process::exit(2);
            }
        }
        Command::Check { notify } => {
            let summary = tw_engine::monitor::check();
            println!("{}", summary.text);
            if notify && summary.attention {
                let to = tw_engine::monitor::load_notify()?;
                let sent = tw_engine::monitor::send(&to, &summary.text)?;
                println!("Sent by {}.", sent.join(" and "));
            }
        }
        Command::Schedule { state } => {
            tw_engine::monitor::schedule(state == "on")?;
            println!("Daily check is {state}.");
            if state == "on"
                && let Err(e) = tw_engine::monitor::load_notify()
            {
                println!("Warning: no message can be sent yet: {e:#}");
            }
        }
        Command::Containers { json } => {
            let report = tw_engine::containers::scan()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", report.render());
            }
        }
        Command::History { json } => {
            require_root()?;
            let list = tw_engine::ops::history(std::path::Path::new("/"));
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else if list.is_empty() {
                println!("Nothing has been changed by HostTuner.");
            } else {
                for c in list {
                    println!(
                        "{}  {:<12} {}{}",
                        tw_engine::tui_tools::utc(c.unix_time),
                        c.state,
                        c.what.join(", "),
                        if c.can_undo() {
                            format!("\n    undo: {}", c.command())
                        } else {
                            String::new()
                        }
                    );
                }
            }
        }
        Command::Audit {
            json,
            fail_on_problem,
        } => {
            let s = scan_host();
            let facts = audit::gather(std::path::Path::new("/"));
            let items = audit::audit(&s, &facts);
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                print!("{}", audit::render(&items));
            }
            if fail_on_problem && items.iter().any(|i| i.severity == audit::Severity::Problem) {
                std::process::exit(2);
            }
        }
        Command::Bench {
            after,
            iperf_peer,
            fio_scratch,
            cpu_only,
            pgbench_db,
            wrk_url,
            node_rpc_port,
            node_beacon_port,
            node_scratch_dir,
        } => {
            require_root()?;
            let options = tw_engine::bench::Options {
                iperf_peer,
                fio_scratch,
                cpu_only,
                pgbench_db,
                wrk_url,
                node_rpc_port,
                node_beacon_port,
                node_scratch_dir,
            };
            eprintln!(
                "{}\nTo start, type MEASURE. Any other answer cancels the test.",
                options.warning()?
            );
            let mut input = String::new();
            std::io::stdin().read_line(&mut input)?;
            anyhow::ensure!(
                input.trim() == "MEASURE",
                "Measurement cancelled. No load was started"
            );
            print!(
                "{}",
                tw_engine::bench::run_approved(std::path::Path::new("/"), &options, after)?
            );
        }
        Command::Run {
            profile,
            iperf_peer,
            cpu_only,
            network,
            node_rpc_port,
            node_beacon_port,
            node_scratch_dir,
        } => {
            let options = tw_engine::bench::Options {
                iperf_peer,
                cpu_only,
                node_rpc_port,
                node_beacon_port,
                node_scratch_dir,
                ..Default::default()
            };
            let settings = tw_engine::wizard::Settings {
                root: "/".into(),
                options,
                require_root: true,
                mainnet: network == Network::Mainnet,
            };
            tw_engine::wizard::run(
                &profile,
                &settings,
                &mut std::io::stdin().lock(),
                &mut std::io::stdout(),
            )?;
        }
        Command::Node { network } => {
            let scan = tw_engine::node::scan_node();
            print!(
                "{}",
                tw_engine::node::render(&scan, network == Network::Mainnet)
            );
            print!("{}", tw_engine::node::live_report(&scan));
        }
        Command::Report {
            full: true,
            profile,
            output,
            ..
        } => {
            use tw_engine::fullreport;
            let text = fullreport::collect(std::path::Path::new("/"), &profile)?;
            match output {
                Some(path) => {
                    let text = if path.extension().is_some_and(|e| e == "html") {
                        fullreport::to_html(&text)
                    } else {
                        text
                    };
                    std::fs::write(&path, text)?;
                    println!("Report written to {}", path.display());
                }
                None => print!("{text}"),
            }
        }
        Command::Report { format, .. } => {
            let root = std::path::Path::new("/");
            if matches!(format, Format::Text) {
                print!("{}", report::render_plan("report", &scan_host(), &[]));
            }
            match tw_engine::bench::load_pair(root) {
                Ok((before, after)) => match format {
                    Format::Text => {
                        print!("{}", tw_engine::bench::render_comparison(&before, &after))
                    }
                    Format::Json => println!(
                        "{}",
                        serde_json::to_string_pretty(&tw_engine::bench::export_json(
                            &before, &after
                        ))?
                    ),
                    Format::Markdown => {
                        print!("{}", tw_engine::bench::export_markdown(&before, &after))
                    }
                },
                Err(_) if matches!(format, Format::Text) => {
                    println!("There is no baseline/repeat measurement pair.")
                }
                Err(e) => anyhow::bail!("There is no measurement pair to export — {e}"),
            }
        }
        Command::Apply {
            profile,
            config,
            consent,
            dry_run,
            expect,
            json,
        } => {
            use tw_engine::unattended;
            let (profile, mut words, expected) = match (&config, profile) {
                (Some(path), None) => {
                    let c = unattended::RunConfig::parse(&std::fs::read_to_string(path)?)?;
                    (c.profile, c.consent, c.expect_plan)
                }
                (None, Some(p)) => (p, Vec::new(), Vec::new()),
                _ => anyhow::bail!("Give either a profile name or --config FILE, not both"),
            };
            words.extend(consent);
            let mut expected = expected;
            expected.extend(expect);
            let scan = scan_host();
            let profile = profiles::load(
                &profile,
                &[std::path::PathBuf::from("/etc/hosttuner/profiles")],
            )?;
            let plan = build_plan(&profile, &scan);
            if !json {
                print!("{}", report::render_profile(&profile, &scan, &plan));
            }
            if dry_run {
                println!();
                print!("{}", unattended::render_dry_run(&plan));
                return Ok(());
            }
            require_root()?;
            let baseline = tw_engine::bench::load_baseline(std::path::Path::new("/"))?;
            anyhow::ensure!(
                tw_engine::bench::matches_host(&baseline, &scan),
                "The baseline belongs to a different configuration; run `sudo ht bench` first"
            );
            anyhow::ensure!(
                !plan.is_empty(),
                "The plan is empty; there is nothing to apply"
            );
            let reboot;
            if words.is_empty() {
                anyhow::ensure!(
                    !json,
                    "With --json give the consent words through --consent"
                );
                println!("To confirm, type APPLY:");
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                anyhow::ensure!(
                    answer.trim() == "APPLY",
                    "Confirmation did not match; no changes made"
                );
                reboot = plan.iter().any(|item| item.reboot_required);
                if reboot {
                    println!(
                        "Some settings need a manual reboot. There will be no automatic reboot. To agree, type WITH REBOOT"
                    );
                    answer.clear();
                    std::io::stdin().read_line(&mut answer)?;
                    anyhow::ensure!(
                        answer.trim() == "WITH REBOOT",
                        "No separate consent. No changes made"
                    );
                }
            } else {
                unattended::check_pinned(&plan, &expected)?;
                reboot = unattended::check_consent(&plan, &words)?;
            }
            let id = tw_engine::apply::apply_confirmed(
                std::path::Path::new("/"),
                &plan,
                true,
                reboot,
                &tw_engine::network_guard::SystemdGuard,
            )?;
            let network = plan.iter().any(|item| item.key.starts_with("net."));
            if json {
                println!(
                    "{}",
                    serde_json::json!({"id": id, "needs_confirm": network, "confirm_seconds": 120})
                );
            } else if network {
                println!(
                    "Settings are applied temporarily; the effect is not yet confirmed by a measurement. Check SSH access within 2 minutes: sudo ht confirm {id}. If the later measurement fails, roll back: sudo ht rollback {id}. Without SSH confirmation HostTuner will cancel the network change automatically."
                );
            } else {
                println!(
                    "Settings are applied, but their effect is not yet confirmed by a measurement. To restore the original values, run: sudo ht rollback {id}."
                );
            }
        }
        Command::Rollback { transaction, only } => {
            require_root()?;
            let root = std::path::Path::new("/");
            match only {
                None => {
                    let id = tw_engine::apply::rollback(root, &transaction)?;
                    println!("Transaction {id} was cancelled; the previous values were restored.");
                }
                Some(only) => {
                    let (id, keys) = tw_engine::apply::rollback_only(
                        root,
                        &transaction,
                        &only,
                        &tw_engine::network_guard::SystemdGuard,
                    )?;
                    println!(
                        "Transaction {id}: restored {}. Its other settings stay.",
                        keys.join(", ")
                    );
                }
            }
        }
        Command::Confirm { transaction } => {
            require_root()?;
            let id = tw_engine::apply::confirm(
                std::path::Path::new("/"),
                &transaction,
                &tw_engine::network_guard::SystemdGuard,
            )?;
            println!("Access confirmed; the automatic rollback for {id} was cancelled.");
        }
        Command::Fix { action } => {
            use tw_engine::{fixes, network_guard::SystemdFixGuard};
            let root = std::path::Path::new("/");
            let ask = |prompt: &str, word: &str| -> anyhow::Result<()> {
                println!("{prompt}");
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                anyhow::ensure!(
                    answer.trim() == word,
                    "Confirmation did not match; no changes made"
                );
                Ok(())
            };
            match action {
                FixAction::List { json: false } => print!("{}", fixes::render_list()),
                FixAction::List { json: true } => remote::fix_list_json()?,
                FixAction::Preview { id } => {
                    print!("{}", fixes::preview(root, &id, &fixes::RealSsh)?)
                }
                FixAction::Apply { id, json: true } => remote::fix_apply_json(&id)?,
                FixAction::Apply { id, json: false } => {
                    require_root()?;
                    print!("{}", fixes::preview(root, &id, &fixes::RealSsh)?);
                    ask("To confirm, type APPLY:", "APPLY")?;
                    if id == "ssh-password-off" {
                        ask(
                            "Passwords will stop working. Type KEY LOGIN OK only if you logged in with your SSH key from a separate session and it worked:",
                            "KEY LOGIN OK",
                        )?;
                    }
                    let tx = fixes::apply(root, &id, true, &fixes::RealSsh, &SystemdFixGuard)?;
                    if fixes::info(&id)?.kind == fixes::FixKind::AutoUpdates {
                        println!("Applied. Undo: sudo ht fix rollback {tx}");
                    } else {
                        println!(
                            "Applied. Do NOT close this session yet.\nOpen a NEW terminal and log in to this server.\nIf that works, run there within {} minutes: sudo ht fix confirm {tx}\nIf you do nothing, the change is undone automatically. Undo now: sudo ht fix rollback {tx}",
                            fixes::CONFIRM_WINDOW / 60
                        );
                    }
                }
                FixAction::Confirm { id } => {
                    require_root()?;
                    ask(
                        "Type ACCESS OK if you reached this server through a NEW session:",
                        "ACCESS OK",
                    )?;
                    let fix = fixes::confirm(root, &id, &SystemdFixGuard)?;
                    println!(
                        "Kept: {fix}. The automatic undo was cancelled. To undo later: sudo ht fix rollback {id}"
                    );
                }
                FixAction::Rollback { id } => {
                    require_root()?;
                    let fix = fixes::rollback(root, &id, &fixes::RealSsh, &SystemdFixGuard)?;
                    println!("Undone: {fix}. The previous settings are active again.");
                }
            }
        }
        Command::Kernel { action } => {
            use tw_engine::kernel;
            let root = std::path::Path::new("/");
            let ask = |prompt: &str, word: &str| -> anyhow::Result<()> {
                println!("{prompt}");
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                anyhow::ensure!(
                    answer.trim() == word,
                    "Confirmation did not match; no changes made"
                );
                Ok(())
            };
            match action {
                KernelAction::Check => {
                    println!("KERNEL CHECK (read-only)");
                    for line in kernel::findings(&kernel::gather(root)) {
                        println!("  {line}");
                    }
                    println!("\n{}", kernel::LIMITS);
                }
                KernelAction::Template { profile } => {
                    print!("{}", kernel::render_template(&profile))
                }
                KernelAction::Build {
                    profile,
                    kernel: version,
                    name,
                } => {
                    require_root()?;
                    ask(
                        "This downloads the kernel sources and builds them here in the background. It takes up to several hours and several GiB of disk, at the lowest priority. Type BUILD KERNEL:",
                        "BUILD KERNEL",
                    )?;
                    println!(
                        "{}",
                        kernel::build_start(root, &profile, &version, name.as_deref())?
                    );
                }
                KernelAction::BuildStatus { json } => {
                    let b = kernel::build_status_now(root);
                    if json {
                        println!("{}", serde_json::to_string(&b)?);
                    } else {
                        println!("{}: {} {}", b.state, b.label, b.version);
                        for l in &b.log {
                            println!("  {l}");
                        }
                    }
                }
                KernelAction::BuildStop => {
                    require_root()?;
                    ask("Type STOP to stop the build:", "STOP")?;
                    println!("{}", kernel::build_stop()?);
                }
                KernelAction::State => println!("{}", kernel::overview(root)),
                KernelAction::Baseline { cpu_only } => {
                    require_root()?;
                    let options = tw_engine::bench::Options {
                        cpu_only,
                        ..Default::default()
                    };
                    eprintln!("{}", options.warning()?);
                    ask("To start, type MEASURE:", "MEASURE")?;
                    print!("{}", tw_engine::bench::baseline_for_kernel(root, &options)?);
                }
                KernelAction::Decide => {
                    require_root()?;
                    let running = kernel::gather(root).running;
                    ask(
                        "If the measurement proves the candidate better, it becomes the DEFAULT kernel; otherwise nothing changes. Type MAKE DEFAULT:",
                        "MAKE DEFAULT",
                    )?;
                    let (_, text) = kernel::decide(root, &running, &kernel::RealKernelSystem)?;
                    println!("{text}");
                }
                KernelAction::Remove { release } => {
                    require_root()?;
                    ask("Type REMOVE KERNEL:", "REMOVE KERNEL")?;
                    let running = kernel::gather(root).running;
                    println!("{}", kernel::remove_candidate(root, &release, &running)?);
                }
                KernelAction::BuildScript {
                    profile,
                    kernel: version,
                    name,
                    out,
                } => {
                    let script = kernel::build_script(&profile, &version, name.as_deref(), false)?;
                    anyhow::ensure!(
                        !out.exists(),
                        "{} already exists; choose another --out",
                        out.display()
                    );
                    std::fs::write(&out, script)?;
                    println!(
                        "Wrote {}. Copy it to a SEPARATE build machine; do not run it on this server.",
                        out.display()
                    );
                }
                KernelAction::ExportConfig { out } => {
                    let release = kernel::gather(root).running;
                    let source = std::path::PathBuf::from(format!("/boot/config-{release}"));
                    anyhow::ensure!(
                        !out.exists(),
                        "{} already exists; choose another --out",
                        out.display()
                    );
                    std::fs::copy(&source, &out)
                        .with_context(|| format!("could not read {}", source.display()))?;
                    println!("Copied {} to {}.", source.display(), out.display());
                }
                KernelAction::Install {
                    deb,
                    secure_boot_signed,
                } => {
                    require_root()?;
                    let pre = kernel::gather(root);
                    for line in kernel::findings(&pre) {
                        println!("  {line}");
                    }
                    let deb = match deb {
                        Some(d) => d,
                        None => {
                            let b = kernel::build_status_now(root);
                            let image = b
                                .debs
                                .iter()
                                .find(|d| d.starts_with("linux-image-"))
                                .context("There is no finished build; give the package path")?;
                            root.join(kernel::WORK).join("out").join(image)
                        }
                    };
                    ask(
                        "This installs a kernel NEXT TO the current one. The default boot entry stays unchanged. Type INSTALL KERNEL:",
                        "INSTALL KERNEL",
                    )?;
                    let release = kernel::install(
                        root,
                        &deb,
                        secure_boot_signed,
                        &pre,
                        &kernel::RealKernelSystem,
                    )?;
                    println!("Installed {release}. Next: sudo ht kernel trial {release}");
                }
                KernelAction::Trial { release } => {
                    require_root()?;
                    let pre = kernel::gather(root);
                    ask(
                        "The NEXT boot (only) will use the candidate kernel; HostTuner does not reboot. Make sure you have console access. Type TRIAL BOOT:",
                        "TRIAL BOOT",
                    )?;
                    let entry = kernel::trial(root, &release, &pre, &kernel::RealKernelSystem)?;
                    println!(
                        "Trial armed ({entry}). Reboot yourself when ready. If the kernel fails to start, the next boot uses the old kernel.\nAfter it boots: sudo ht kernel measure"
                    );
                }
                KernelAction::Measure {
                    cpu_only,
                    iperf_peer,
                } => {
                    require_root()?;
                    let options = tw_engine::bench::Options {
                        cpu_only,
                        iperf_peer,
                        ..Default::default()
                    };
                    eprintln!("{}", options.warning()?);
                    ask("To start, type MEASURE:", "MEASURE")?;
                    print!("{}", tw_engine::bench::run_for_kernel(root, &options)?);
                }
                KernelAction::Promote => {
                    require_root()?;
                    let running = kernel::gather(root).running;
                    let blockers = kernel::promote_blockers(root, &running);
                    anyhow::ensure!(
                        blockers.is_empty(),
                        "Refused:\n  - {}",
                        blockers.join("\n  - ")
                    );
                    ask(
                        "Tests passed. Make the candidate the DEFAULT kernel? Type MAKE DEFAULT:",
                        "MAKE DEFAULT",
                    )?;
                    let entry = kernel::promote(root, &running, &kernel::RealKernelSystem)?;
                    println!("Default boot entry is now {entry}. Undo with: sudo ht kernel revert");
                }
                KernelAction::Revert => {
                    require_root()?;
                    ask("Type REVERT KERNEL:", "REVERT KERNEL")?;
                    let prev = kernel::revert(root, &kernel::RealKernelSystem)?;
                    println!("Default boot entry restored to {prev}. Reboot to use it.");
                }
                KernelAction::Abandon => {
                    require_root()?;
                    kernel::abandon(root, &kernel::RealKernelSystem)?;
                    println!("Pending trial boot cancelled.");
                }
                KernelAction::Status => print!(
                    "{}",
                    kernel::render_status(root, &kernel::gather(root).running)
                ),
            }
        }
        Command::FixGuard { id } => {
            require_root()?;
            if tw_engine::fixes::guard_tick(
                std::path::Path::new("/"),
                &id,
                &tw_engine::fixes::RealSsh,
                &tw_engine::network_guard::SystemdFixGuard,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs(),
            )? {
                println!("Unconfirmed fix {id} was undone automatically.");
            }
        }
        Command::RollbackGuard { transaction } => {
            require_root()?;
            if tw_engine::apply::rollback_guard(
                std::path::Path::new("/"),
                &transaction,
                &tw_engine::network_guard::SystemdGuard,
            )? {
                println!("Unconfirmed transaction {transaction} was cancelled automatically.");
            }
        }
    }
    Ok(())
}

fn require_root() -> anyhow::Result<()> {
    #[cfg(unix)]
    anyhow::ensure!(
        tw_engine::sys::is_root(),
        "This command needs root; run it through sudo"
    );
    Ok(())
}
