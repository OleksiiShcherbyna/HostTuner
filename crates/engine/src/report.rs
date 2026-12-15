use crate::{HostScan, Recommendation};
pub fn render_plan(profile: &str, scan: &HostScan, items: &[Recommendation]) -> String {
    render_plan_with_sources(
        profile,
        scan,
        items,
        crate::profiles::builtin(profile)
            .ok()
            .map(|p| p.sources)
            .unwrap_or_default(),
    )
}

pub fn render_profile(
    profile: &crate::Profile,
    scan: &HostScan,
    items: &[Recommendation],
) -> String {
    let mut output = render_plan_with_sources(&profile.id, scan, items, profile.sources.clone());
    output.push_str(&categories(profile, scan, items));
    for check in observed(profile, scan) {
        output.push_str(&format!("\nCheck: {} · {}\n  Support: {}. {}\n  What to do: {}\n  Risk: {}\n  VM measurement: {}\n", check.area, check.id, check.support, check.observed, check.summary, check.risk, check.vm_note));
    }
    if !profile.checks.is_empty() {
        output.push_str("\nComparison: run `sudo tw bench` before applying and `sudo tw bench --after` afterwards. Governor, IRQ and scheduler values show that a setting changed, but do not prove lower latency on a physical server.\n");
    }
    output
}

fn render_plan_with_sources(
    profile: &str,
    scan: &HostScan,
    items: &[Recommendation],
    sources: Vec<String>,
) -> String {
    let mut out = format!(
        "Profile: {profile}\nOS: {}\nKernel: {}\nArchitecture: {}\nSupported platform: {}\n",
        scan.os.as_deref().unwrap_or("not determined"),
        scan.kernel.as_deref().unwrap_or("not determined"),
        scan.architecture,
        if scan.supported_platform { "yes" } else { "no" }
    );
    if !sources.is_empty() {
        out.push_str("Profile sources:\n");
        for source in sources {
            out.push_str(&format!("  - {source}\n"));
        }
    }
    if !scan.supported_platform {
        out.push_str(UNSUPPORTED);
        out.push('\n');
    }
    if let Some(delta) = scan.listen_overflow_delta {
        out.push_str(&format!(
            "TCP overflow delta over a short interval: {}.\n",
            delta
        ));
    }
    if items.is_empty() {
        out.push_str("No changes are recommended: there are no confirmed matching conditions.\n");
        if let Some(note) = web_note(profile, scan) {
            out.push_str(note);
            out.push('\n');
        }
    }
    for item in items {
        out.push_str(&format!("\n{}\n  {}: {} → {}\n  Why: {}\n  Expected effect: {}\n  Risk: {}\n  Service restart: {}\n  Reboot: {}\n  Basis: {}\n", item.id, item.key, item.current, item.proposed, item.summary, item.expected_effect, item.risk, item.service_restart.as_deref().unwrap_or("not required"), if item.reboot_required {"yes"} else {"no"}, item.evidence));
    }
    out
}

/// What a profile says about one setting, with what was decided for it on this server.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Considered {
    pub key: String,
    pub target: String,
    pub current: Option<String>,
    /// `apply`, `already`, `unsupported` or `skipped`.
    pub group: &'static str,
    /// `apply`, `already`, `unavailable`, `no-grounds`, `missing` or `conflict`.
    pub reason: &'static str,
    /// The reason in words.
    pub text: String,
    /// The evidence that is missing.
    pub unmet: Vec<String>,
    pub id: String,
    pub summary: String,
    pub risk: String,
    pub source: String,
    pub support: String,
    pub avoid_when: String,
}

#[derive(Clone, Copy)]
struct About<'a> {
    id: &'a str,
    summary: &'a str,
    risk: &'a str,
    source: &'a str,
    support: &'a str,
    avoid_when: &'a str,
}

/// Every setting the profile looks at, once per device or CPU it concerns.
pub fn considered(
    profile: &crate::Profile,
    scan: &HostScan,
    items: &[Recommendation],
) -> Vec<Considered> {
    let mut all = Vec::new();
    let mut classify = |key: &str,
                        current: Option<&str>,
                        target: &str,
                        supported: bool,
                        about: About,
                        unmet: &[String]| {
        let (group, reason, text) = if !unmet.is_empty() {
            let text = format!("Required evidence is missing: {}", unmet.join(", "));
            ("skipped", "missing", text)
        } else {
            let (group, reason, text) =
                if !scan.supported_platform || current.is_none() || !supported {
                    let text = "The interface or the needed value is unavailable";
                    ("unsupported", "unavailable", text)
                } else if current == Some(target) && !scan.conflicts.tuned {
                    ("already", "already", "The value is already set")
                } else if let Some(text) = scan.conflicts.reason(key) {
                    ("skipped", "conflict", text)
                } else if items.iter().any(|r| r.key == key) {
                    ("apply", "apply", "Conditions are met")
                } else {
                    let text =
                        "No grounds for a change. Check the load and the application's queue limit";
                    ("skipped", "no-grounds", text)
                };
            (group, reason, text.to_owned())
        };
        all.push(Considered {
            key: key.to_owned(),
            target: target.to_owned(),
            current: current.map(str::to_owned),
            group,
            reason,
            text,
            unmet: unmet.to_vec(),
            id: about.id.to_owned(),
            summary: about.summary.to_owned(),
            risk: about.risk.to_owned(),
            source: about.source.to_owned(),
            support: about.support.to_owned(),
            avoid_when: about.avoid_when.to_owned(),
        });
    };
    for rule in &profile.rules {
        let current = scan.sysctls.get(&rule.key).map(String::as_str);
        classify(
            &rule.key,
            current,
            &rule.value,
            current.is_some_and(|v| v.parse::<u32>().is_ok()),
            About {
                id: &rule.id,
                summary: &rule.summary,
                risk: &rule.risk,
                source: &rule.source,
                support: &rule.support,
                avoid_when: &rule.avoid_when,
            },
            &scan.unmet_evidence(&rule.requires),
        );
    }
    for check in &profile.checks {
        let details = About {
            id: &check.id,
            summary: &check.summary,
            risk: &check.risk,
            source: &check.source,
            support: &check.support,
            avoid_when: &check.avoid_when,
        };
        let unmet = scan.unmet_evidence(&check.requires);
        let nvme_only = check.requires.iter().any(|r| r == "nvme");
        match check.interface.as_str() {
            "cpu-governor" => {
                if scan.cpu_governors.is_empty() {
                    classify("cpu-governor", None, &check.target, false, details, &unmet);
                }
                for (cpu, current) in &scan.cpu_governors {
                    let supported = scan
                        .cpu_governor_options
                        .get(cpu)
                        .is_some_and(|opts| opts.contains(&check.target));
                    classify(
                        &format!("cpu:{cpu}"),
                        Some(current),
                        &check.target,
                        supported,
                        details,
                        &unmet,
                    );
                }
            }
            "io-scheduler" => {
                if scan.io_scheduler_options.is_empty() {
                    classify("io-scheduler", None, "auto", false, details, &unmet);
                }
                for (dev, opts) in &scan.io_scheduler_options {
                    if nvme_only && !dev.starts_with("nvme") {
                        continue;
                    }
                    let target = match scan.disk_rotational.get(dev) {
                        Some(true) => "mq-deadline",
                        Some(false) => "none",
                        None => "not determined",
                    };
                    classify(
                        &format!("block:{dev}"),
                        scan.io_schedulers.get(dev).map(String::as_str),
                        target,
                        opts.iter().any(|v| v == target),
                        details,
                        &unmet,
                    );
                }
            }
            _ => {}
        }
    }
    all
}

fn categories(profile: &crate::Profile, scan: &HostScan, items: &[Recommendation]) -> String {
    let all = considered(profile, scan, items);
    let mut out = String::new();
    for (heading, group) in [
        ("Apply", "apply"),
        ("Already configured", "already"),
        ("Not supported", "unsupported"),
        ("Dangerous — skipped", "skipped"),
    ] {
        let inside: Vec<_> = all.iter().filter(|c| c.group == group).collect();
        out.push_str(&format!("\n{heading} ({})\n", inside.len()));
        for c in inside {
            out.push_str(&format!("  • {} ({}) — {}", c.key, c.target, c.text));
            if !c.source.is_empty() {
                out.push_str(&format!(
                    "\n    Conditions: {}\n    Do not apply when: {}\n    Source: {}",
                    c.support, c.avoid_when, c.source
                ));
            }
            out.push('\n');
        }
    }
    out
}

const UNSUPPORTED: &str =
    "Automatic recommendations are off: the OS or architecture is outside the support list.";

/// Why the web profile proposes nothing.
fn web_note(profile: &str, scan: &HostScan) -> Option<&'static str> {
    if profile != "web" {
        return None;
    }
    if scan.listen_overflow_delta.unwrap_or(0) == 0 {
        return Some(
            "No growth of ListenOverflows was seen in the short interval; past accumulated values are not evidence of a current problem.",
        );
    }
    let attributed = scan
        .listener_queues
        .iter()
        .any(|l| l.at_capacity() && l.process.is_some() && l.pid.is_some());
    Some(if attributed {
        "A candidate queue was found, but the application must request a backlog above the current limit. Check the application configuration; there is no automatic change without this evidence."
    } else {
        "The overflow counter is shared by the network namespace; no full TCP backlog with a known process and port was found. The setting is not offered."
    })
}

/// Sentences about the plan as a whole.
pub fn notes(profile: &str, scan: &HostScan, items: &[Recommendation]) -> Vec<&'static str> {
    let unsupported = (!scan.supported_platform).then_some(UNSUPPORTED);
    let web = items.is_empty().then(|| web_note(profile, scan)).flatten();
    unsupported.into_iter().chain(web).collect()
}

/// A check of a profile: what it can see on this server. Checks describe, rules change.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Observed {
    pub area: String,
    pub id: String,
    pub support: &'static str,
    pub observed: String,
    pub summary: String,
    pub risk: String,
    pub vm_note: String,
}

pub fn observed(profile: &crate::Profile, scan: &HostScan) -> Vec<Observed> {
    profile
        .checks
        .iter()
        .map(|check| {
            let (support, observed) = match check.interface.as_str() {
                "cpu-governor" if scan.cpu_governors.is_empty() => (
                    "not supported / not visible",
                    "cpufreq interface is missing".to_owned(),
                ),
                "cpu-governor" => {
                    let supported = scan
                        .cpu_governor_options
                        .values()
                        .filter(|values| values.iter().any(|v| v == &check.target))
                        .count();
                    (
                        if supported == scan.cpu_governors.len() {
                            "supported"
                        } else {
                            "partly or not supported"
                        },
                        format!(
                            "governors: {}/{} CPUs support {}; current: {}",
                            supported,
                            scan.cpu_governors.len(),
                            check.target,
                            scan.cpu_governors
                                .iter()
                                .map(|(cpu, v)| format!("{cpu}={v}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    )
                }
                "irq" => (
                    if scan.irq_counts.is_empty() {
                        "counters unavailable"
                    } else {
                        "observation only"
                    },
                    format!(
                        "IRQ entries: {}; irqbalance available: {}",
                        scan.irq_counts.len(),
                        if scan.irqbalance_available {
                            "yes"
                        } else {
                            "no"
                        }
                    ),
                ),
                "thp" => (
                    "observation only",
                    format!(
                        "Transparent Huge Pages mode: {}",
                        scan.thp.as_deref().unwrap_or("unknown")
                    ),
                ),
                "hugepages" => (
                    if scan.sysctls.contains_key("vm.nr_hugepages") {
                        "supported, no automatic change"
                    } else {
                        "interface unavailable"
                    },
                    format!(
                        "current vm.nr_hugepages={}",
                        scan.sysctls
                            .get("vm.nr_hugepages")
                            .map(String::as_str)
                            .unwrap_or("unknown")
                    ),
                ),
                "io-scheduler" => (
                    if scan.io_scheduler_options.is_empty() {
                        "no devices detected"
                    } else {
                        "checked on detected devices"
                    },
                    scan.io_scheduler_options
                        .iter()
                        .map(|(d, opts)| {
                            format!(
                                "{d}: now {}, available {}",
                                scan.io_schedulers.get(d).map(String::as_str).unwrap_or("?"),
                                opts.join("/")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
                "network" => (
                    if scan.sysctls.contains_key("net.core.somaxconn") {
                        "supported when overflow is measured"
                    } else {
                        "interface unavailable"
                    },
                    format!(
                        "net.core.somaxconn={}",
                        scan.sysctls
                            .get("net.core.somaxconn")
                            .map(String::as_str)
                            .unwrap_or("unknown")
                    ),
                ),
                "swappiness" => (
                    if scan.sysctls.contains_key("vm.swappiness") {
                        "supported"
                    } else {
                        "interface unavailable"
                    },
                    format!(
                        "current vm.swappiness={}",
                        scan.sysctls
                            .get("vm.swappiness")
                            .map(String::as_str)
                            .unwrap_or("unknown")
                    ),
                ),
                _ => ("unknown", String::new()),
            };
            Observed {
                area: check.area.clone(),
                id: check.id.clone(),
                support,
                observed,
                summary: check.summary.clone(),
                risk: check.risk.clone(),
                vm_note: check.vm_note.clone(),
            }
        })
        .collect()
}
