//! Shared path for the wizard and `tw run`: the same steps, consents and checks.
use crate::{Profile, Recommendation, apply, bench, build_plan, network_guard, profiles, report};
use std::io::{BufRead, Write};

pub const STEPS: [&str; 9] = [
    "Check",
    "What the server is for",
    "Measure before",
    "Plan",
    "Consent",
    "Apply",
    "Access check",
    "Measure after",
    "Keep or roll back",
];

/// Task choices: (human-readable name, profile ID).
pub const PURPOSES: [(&str, &str); 6] = [
    ("Website", "web"),
    ("Database", "database"),
    ("Blockchain node", "blockchain"),
    ("Low latency", "low-latency"),
    ("File server", "files"),
    ("Not sure (diagnostics only)", "common"),
];

/// Terms and a one-phrase explanation for each.
pub const GLOSSARY: [(&str, &str); 14] = [
    (
        "sysctl",
        "a Linux kernel setting that can be changed without a reboot",
    ),
    (
        "swappiness",
        "how readily the system moves memory out to disk",
    ),
    (
        "governor",
        "the mode by which the processor changes its frequency",
    ),
    (
        "scheduler",
        "the order in which the kernel sends requests to the disk",
    ),
    (
        "IRQ",
        "interrupt: a signal from a device that distracts the processor",
    ),
    (
        "huge pages",
        "large memory pages that cut the overhead of big programs",
    ),
    (
        "somaxconn",
        "length of the queue of incoming connections to a program",
    ),
    ("backlog", "queue of connections not yet accepted"),
    ("p95", "the time within which 95% of operations finish"),
    ("p99", "the time within which 99% of operations finish"),
    ("median", "the middle value of five runs"),
    ("TuneD", "a service that changes server settings on its own"),
    (
        "transaction",
        "a set of changes that is rolled back as a whole",
    ),
    (
        "rollback",
        "restoring all values to what they were before applying",
    ),
];

pub fn progress(step: usize) -> String {
    let parts: Vec<String> = STEPS
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mark = match i.cmp(&step) {
                std::cmp::Ordering::Less => "✓",
                std::cmp::Ordering::Equal => "●",
                std::cmp::Ordering::Greater => "○",
            };
            format!("{mark} {name}")
        })
        .collect();
    format!(
        "Step {} of {}: {}\n{}",
        step + 1,
        STEPS.len(),
        STEPS[step],
        parts.join(" → ")
    )
}

/// Explanations only for the terms that appear in the text.
pub fn glossary_for(text: &str) -> String {
    let lower = text.to_lowercase();
    let found: Vec<String> = GLOSSARY
        .iter()
        .filter(|(term, _)| lower.contains(&term.to_lowercase()))
        .map(|(term, meaning)| format!("  • {term} — {meaning}"))
        .collect();
    if found.is_empty() {
        String::new()
    } else {
        format!("\nWhat the words mean:\n{}\n", found.join("\n"))
    }
}

pub fn canonical_profile(name: &str) -> &str {
    match name {
        "file-server" | "files" => "files",
        "blockchain" | "ethereum" => "ethereum-node",
        other => other,
    }
}

pub fn load_profile(name: &str) -> anyhow::Result<Profile> {
    let id = canonical_profile(name);
    if id == "common" {
        return profiles::builtin(id);
    }
    profiles::load(id, &["/etc/tunewright/profiles".into()])
}

pub struct Settings {
    pub root: std::path::PathBuf,
    pub options: bench::Options,
    /// Tests do not need root; real runs always set this to true.
    pub require_root: bool,
    /// Declared network. Testnet is the default; mainnet needs an extra typed confirmation.
    pub mainnet: bool,
}

fn ask(input: &mut dyn BufRead) -> anyhow::Result<String> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn is_root() -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub fn is_node_profile(id: &str) -> bool {
    matches!(id, "validator-base" | "ethereum-node")
}

/// Safety gate for node hosts. Testnet by default; mainnet needs a strong warning and a typed phrase.
fn node_gate(
    node: &crate::node::NodeScan,
    mainnet: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    use crate::node::detect::NetworkClass;
    let looks_like_mainnet = node
        .clients
        .iter()
        .any(|c| c.network != NetworkClass::Testnet);
    if !mainnet {
        anyhow::ensure!(
            !looks_like_mainnet,
            "A detected client is on mainnet or its network is not stated, but you declared testnet. Nothing was changed. Re-run with --network mainnet if this is really mainnet"
        );
        return Ok(());
    }
    writeln!(
        out,
        "\nWARNING: MAINNET. This host may hold real funds and a live validator. A bad change can cause missed duties, penalties or slashing. Tunewright never starts, stops or restarts clients and never reads keys, but the changes it applies still affect a live node. Test on a testnet first.\nTo continue, type MAINNET:"
    )?;
    anyhow::ensure!(
        ask(input)? == "MAINNET",
        "Mainnet was not confirmed. Nothing was changed"
    );
    Ok(())
}

fn needs_ssh_check(plan: &[Recommendation]) -> bool {
    plan.iter().any(|item| item.key.starts_with("net."))
}

fn verdict_is_bad(text: &str) -> bool {
    text.contains("unconfirm")
        || text.contains("NOT CONFIRM")
        || text.contains("worse")
        || text.contains("Worse")
}

/// Full `tw run` path. Any answer other than the exact consent word means refusal.
pub fn run(
    profile_name: &str,
    settings: &Settings,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !settings.require_root || is_root(),
        "This command changes the system and measures load: run it through sudo"
    );
    // 1. Check (read-only)
    writeln!(out, "{}\n", progress(0))?;
    let host = crate::scan_host();
    write!(out, "{}", report::render_plan("server check", &host, &[]))?;
    let facts = crate::audit::gather(&settings.root);
    let items = crate::audit::audit(&host, &facts);
    let notable: Vec<_> = items
        .iter()
        .filter(|i| i.severity >= crate::audit::Severity::Warn)
        .collect();
    if notable.is_empty() {
        writeln!(out, "Security audit: nothing notable found.")?;
    } else {
        writeln!(
            out,
            "Security audit ({} item(s) need attention; details: tw audit):",
            notable.len()
        )?;
        for item in notable.iter().take(8) {
            writeln!(out, "• [{}] {}", item.area, item.text)?;
        }
    }
    anyhow::ensure!(
        host.supported_platform,
        "This system is outside the tested list (Ubuntu 24.04 and Debian 13 on x86-64 or aarch64). Changing nothing"
    );
    // 2. What the server is for
    writeln!(out, "\n{}", progress(1))?;
    let profile = load_profile(profile_name)?;
    writeln!(out, "Task chosen: {}\n", profile.title)?;
    if canonical_profile(profile_name) == "common" {
        writeln!(
            out,
            "Diagnostics-only mode: no changes will be made. The check above is the whole result."
        )?;
        return Ok(());
    }
    if is_node_profile(&profile.id) {
        let node = crate::node::scan_node();
        write!(
            out,
            "\n{}{}",
            crate::node::render(&node, settings.mainnet),
            crate::node::live_report(&node)
        )?;
        node_gate(&node, settings.mainnet, input, out)?;
    }
    // 3. Measure before
    writeln!(out, "\n{}", progress(2))?;
    writeln!(
        out,
        "{}\nTo start, type MEASURE. Any other answer cancels the run.",
        settings.options.warning()?
    )?;
    anyhow::ensure!(
        ask(input)? == "MEASURE",
        "Measurement cancelled. No load was started and nothing changed"
    );
    writeln!(
        out,
        "{}",
        bench::run_approved(&settings.root, &settings.options, false)?
    )?;
    if let Ok(baseline) = bench::load_baseline(&settings.root) {
        let data = bench::baseline_data(&baseline);
        writeln!(
            out,
            "\n{}\n\n{}",
            crate::chart_view::plain(&data),
            bench::analysis(&baseline, None, &data, host.virtualization.is_some())
        )?;
    }
    // 4. Plan
    writeln!(out, "\n{}", progress(3))?;
    let host = crate::scan_host();
    let baseline = bench::load_baseline(&settings.root)?;
    anyhow::ensure!(
        bench::matches_host(&baseline, &host),
        "The baseline belongs to a different configuration. Run again"
    );
    let plan = build_plan(&profile, &host);
    let preview = report::render_profile(&profile, &host, &plan);
    writeln!(out, "{preview}{}", glossary_for(&preview))?;
    if plan.is_empty() {
        writeln!(out, "There are no suitable changes. Nothing was changed.")?;
        return Ok(());
    }
    // 5. Consent
    writeln!(out, "\n{}", progress(4))?;
    writeln!(
        out,
        "All changes can be undone with `sudo tw rollback ID`.\nTo apply, type APPLY. Any other answer changes nothing:"
    )?;
    anyhow::ensure!(
        ask(input)? == "APPLY",
        "Confirmation did not match. No changes made"
    );
    let reboot = plan.iter().any(|item| item.reboot_required);
    if reboot {
        writeln!(
            out,
            "Some settings take effect only after a manual reboot; the program will not reboot the server. For separate consent type WITH REBOOT:"
        )?;
        anyhow::ensure!(
            ask(input)? == "WITH REBOOT",
            "No separate consent to reboot. No changes made"
        );
    }
    // 6. Apply
    writeln!(out, "\n{}", progress(5))?;
    let id = apply::apply_confirmed(
        &settings.root,
        &plan,
        true,
        reboot,
        &network_guard::SystemdGuard,
    )?;
    writeln!(out, "Changes were made. Transaction ID: {id}")?;
    // 7. Access check
    writeln!(out, "\n{}", progress(6))?;
    if needs_ssh_check(&plan) {
        writeln!(
            out,
            "Network settings were changed. Open a NEW SSH session and make sure login works. Then type ACCESS OK. Without confirmation within 2 minutes the settings roll back by themselves:"
        )?;
        if ask(input)? == "ACCESS OK" {
            apply::confirm(&settings.root, &id, &network_guard::SystemdGuard)?;
            writeln!(
                out,
                "Access confirmed, the auto-rollback timer was cancelled."
            )?;
        } else {
            writeln!(
                out,
                "Access not confirmed. The auto-rollback timer stays active: the settings will revert by themselves. Stopping. To revert manually: sudo tw rollback {id}"
            )?;
            return Ok(());
        }
    } else {
        writeln!(
            out,
            "Network settings were not changed, so no separate access check is needed."
        )?;
    }
    // 8. Measure after
    writeln!(out, "\n{}", progress(7))?;
    writeln!(
        out,
        "{}\nTo measure again, type MEASURE. Without it the effect stays unconfirmed:",
        settings.options.warning()?
    )?;
    let verdict = if ask(input)? == "MEASURE" {
        let text = bench::run_approved(&settings.root, &settings.options, true)?;
        writeln!(out, "{text}")?;
        if let Ok((before, after)) = bench::load_pair(&settings.root) {
            let data = bench::chart_data(&before, &after);
            let virtualized = host.virtualization.is_some();
            writeln!(
                out,
                "\n{}\n\n{}",
                crate::chart_view::plain(&data),
                bench::analysis(&before, Some(&after), &data, virtualized)
            )?;
        }
        text
    } else {
        let text = "Repeat measurement not done: effect NOT CONFIRMED.".to_string();
        writeln!(out, "{text}")?;
        text
    };
    // 9. Keep or roll back
    writeln!(out, "\n{}", progress(8))?;
    if verdict_is_bad(&verdict) {
        writeln!(out, "Improvement not confirmed. Rollback is recommended.")?;
    }
    writeln!(out, "Type KEEP or ROLLBACK:")?;
    match ask(input)?.as_str() {
        "ROLLBACK" => {
            apply::rollback(&settings.root, &id)?;
            writeln!(
                out,
                "Transaction {id} was cancelled. The previous values were restored."
            )?;
        }
        "KEEP" => writeln!(
            out,
            "Changes kept. Roll back at any time: sudo tw rollback {id}"
        )?,
        _ => writeln!(
            out,
            "No choice made, the changes stay. Roll back at any time: sudo tw rollback {id}"
        )?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_marks_done_current_and_next() {
        let text = progress(2);
        assert!(text.starts_with("Step 3 of 9: Measure before"));
        assert!(text.contains("✓ Check"));
        assert!(text.contains("● Measure before"));
        assert!(text.contains("○ Keep or roll back"));
    }

    #[test]
    fn glossary_explains_only_present_terms() {
        let text = glossary_for("vm.swappiness and governor, p99");
        assert!(text.contains("swappiness —") && text.contains("governor —"));
        assert!(text.contains("p99 —"));
        assert!(!text.contains("TuneD —"));
        assert!(glossary_for("nothing").is_empty());
    }

    #[test]
    fn every_glossary_phrase_is_one_sentence() {
        for (_, meaning) in GLOSSARY {
            assert!(!meaning.contains(". ") && !meaning.ends_with('.'));
        }
    }

    #[test]
    fn file_server_alias_maps_to_files() {
        assert_eq!(canonical_profile("file-server"), "files");
        assert_eq!(canonical_profile("web"), "web");
    }

    #[test]
    fn purposes_cover_all_requested_tasks() {
        assert_eq!(PURPOSES.len(), 6);
        assert!(PURPOSES.iter().any(|(_, id)| *id == "common"));
    }

    #[test]
    fn declined_measurement_stops_before_any_change() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            root: dir.path().into(),
            options: bench::Options::default(),
            require_root: false,
            mainnet: false,
        };
        let mut out = Vec::new();
        let result = run("low-latency", &settings, &mut "no\n".as_bytes(), &mut out);
        // On an unsupported host stopping is also safe; in both cases nothing is written.
        assert!(result.is_err());
        assert!(!dir.path().join("var/lib/tunewright").exists());
    }

    #[test]
    fn root_is_required_for_real_runs() {
        if is_root() {
            return;
        }
        let settings = Settings {
            root: "/nonexistent".into(),
            options: bench::Options::default(),
            require_root: true,
            mainnet: false,
        };
        let mut out = Vec::new();
        assert!(run("web", &settings, &mut "".as_bytes(), &mut out).is_err());
        assert!(out.is_empty());
    }
}
