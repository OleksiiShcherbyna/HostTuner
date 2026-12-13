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
    for check in &profile.checks {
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
        output.push_str(&format!("\nCheck: {} · {}\n  Support: {support}. {observed}\n  What to do: {}\n  Risk: {}\n  VM measurement: {}\n", check.area, check.id, check.summary, check.risk, check.vm_note));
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
        out.push_str(
            "Automatic recommendations are off: the OS or architecture is outside the support list.\n",
        );
    }
    if let Some(delta) = scan.listen_overflow_delta {
        out.push_str(&format!(
            "TCP overflow delta over a short interval: {}.\n",
            delta
        ));
    }
    if items.is_empty() {
        out.push_str("No changes are recommended: there are no confirmed matching conditions.\n");
        if profile == "web" {
            if scan.listen_overflow_delta.unwrap_or(0) > 0 {
                let attributed = scan.listener_queues.iter().any(|listener| {
                    listener.at_capacity() && listener.process.is_some() && listener.pid.is_some()
                });
                if !attributed {
                    out.push_str("The overflow counter is shared by the network namespace; no full TCP backlog with a known process and port was found. The setting is not offered.\n");
                } else {
                    out.push_str("A candidate queue was found, but the application must request a backlog above the current limit. Check the application configuration; there is no automatic change without this evidence.\n");
                }
            } else {
                out.push_str("No growth of ListenOverflows was seen in the short interval; past accumulated values are not evidence of a current problem.\n");
            }
        }
    }
    for item in items {
        out.push_str(&format!("\n{}\n  {}: {} → {}\n  Why: {}\n  Expected effect: {}\n  Risk: {}\n  Service restart: {}\n  Reboot: {}\n  Basis: {}\n", item.id, item.key, item.current, item.proposed, item.summary, item.expected_effect, item.risk, item.service_restart.as_deref().unwrap_or("not required"), if item.reboot_required {"yes"} else {"no"}, item.evidence));
    }
    out
}

fn categories(profile: &crate::Profile, scan: &HostScan, items: &[Recommendation]) -> String {
    let mut groups: [Vec<String>; 4] = Default::default();
    let mut classify = |key: &str,
                        current: Option<&str>,
                        target: &str,
                        supported: bool,
                        details: [&str; 3],
                        unmet: &[String]| {
        let unmet_reason = format!("Required evidence is missing: {}", unmet.join(", "));
        let (group, reason) = if !unmet.is_empty() {
            (3, unmet_reason.as_str())
        } else if !scan.supported_platform || current.is_none() || !supported {
            (2, "The interface or the needed value is unavailable")
        } else if current == Some(target) && !scan.conflicts.tuned {
            (1, "The value is already set")
        } else if let Some(reason) = scan.conflicts.reason(key) {
            (3, reason)
        } else if items.iter().any(|r| r.key == key) {
            (0, "Conditions are met")
        } else {
            (
                3,
                "No grounds for a change. Check the load and the application's queue limit",
            )
        };
        let mut line = format!("  • {key} ({target}) — {reason}");
        let [source, support, avoid] = details;
        if !source.is_empty() {
            line.push_str(&format!(
                "\n    Conditions: {support}\n    Do not apply when: {avoid}\n    Source: {source}"
            ));
        }
        groups[group].push(line);
    };
    for rule in &profile.rules {
        let current = scan.sysctls.get(&rule.key).map(String::as_str);
        classify(
            &rule.key,
            current,
            &rule.value,
            current.is_some_and(|v| v.parse::<u32>().is_ok()),
            [&rule.source, &rule.support, &rule.avoid_when],
            &scan.unmet_evidence(&rule.requires),
        );
    }
    for check in &profile.checks {
        let details = [
            check.source.as_str(),
            check.support.as_str(),
            check.avoid_when.as_str(),
        ];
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
    let mut out = String::new();
    for (heading, lines) in [
        "Apply",
        "Already configured",
        "Not supported",
        "Dangerous — skipped",
    ]
    .into_iter()
    .zip(groups)
    {
        out.push_str(&format!("\n{heading} ({})\n", lines.len()));
        for line in lines {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}
