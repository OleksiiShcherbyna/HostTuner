//! Commands with machine-readable output, used by the `twc` client over SSH. Changes keep the
//! same rule as everywhere else: the consent word is read from standard input.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    io::{Read, Seek, Write},
    path::Path,
};
use tw_engine::{audit, fixes, network_guard::SystemdFixGuard, ops, scan_host, updates};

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
    /// `apt-get update`: fetch the package lists, change no package.
    Refresh,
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

/// Everything a first look at a server needs, in one read-only run.
pub fn overview() -> Result<()> {
    crate::require_root()?;
    let root = Path::new("/");
    let scan = scan_host();
    let items = audit::audit(&scan, &audit::gather(root));
    let (packages, updates_error) = match updates::available() {
        Ok(list) => (json!(list), Value::Null),
        Err(e) => (Value::Null, json!(format!("{e:#}"))),
    };
    print_json(&json!({
        "scan": scan,
        "audit": items,
        "updates": packages,
        "updates_error": updates_error,
        "reboot_required": updates::reboot_required(),
        "history": ops::history(root),
        // `null` when needrestart is not installed.
        "services": ops::services_to_restart().ok(),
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

/// Shows apt's log while it runs. apt has its own session, so a lost connection ends this
/// program but not the upgrade.
fn follow(action: &updates::Action) -> Result<()> {
    let mut running = updates::start(action)?;
    println!("Log: {}", running.log.display());
    let mut log = std::fs::File::open(&running.log)?;
    let mut position = 0;
    // An unfinished last line waits for its end.
    let mut pending = Vec::new();
    loop {
        let status = running.child.try_wait()?;
        log.seek(std::io::SeekFrom::Start(position))?;
        position += log.read_to_end(&mut pending)? as u64;
        std::io::stdout().write_all(&readable(&mut pending, status.is_some()))?;
        std::io::stdout().flush()?;
        if let Some(status) = status {
            anyhow::ensure!(
                status.success(),
                "apt failed; the full log is {}",
                running.log.display()
            );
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
        UpdatesAction::Refresh => {
            crate::require_root()?;
            follow(&updates::Action::Refresh)?;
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
            follow(&action)?;
            println!("Done.");
            if updates::reboot_required() {
                println!("A reboot is required. Tunewright never reboots by itself.");
            }
        }
    }
    Ok(())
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
                anyhow::ensure!(ops::may_restart(name), "Tunewright does not restart {name}");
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
                "reason": conditions.err().map(|e| format!("{e:#}")),
            })
        })
        .collect();
    print_json(&json!(list));
    Ok(())
}

/// `tw fix apply ID --json`: the preview and questions go to the error stream, the result to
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
