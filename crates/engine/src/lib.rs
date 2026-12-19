pub mod about;
pub mod access;
pub mod accounts;
pub mod alerts;
pub mod apply;
pub mod audit;
pub mod autoupdates;
pub mod backup;
pub mod bench;
pub mod certs;
pub mod chart_view;
pub mod cisfix;
pub mod cleanup;
pub mod compliance;
pub mod compose;
pub mod conflicts;
pub mod containers;
pub mod cve;
pub mod databases;
pub mod diagnose;
pub mod diskspace;
pub mod disktree;
pub mod docker;
pub mod drift;
pub mod exec;
pub mod fail2ban;
pub mod files;
pub mod fixes;
pub mod fullreport;
pub mod hardware;
pub mod health;
pub mod imgscan;
pub mod journal;
pub mod kernel;
pub mod logrotate;
pub mod lowlat;
pub mod metrics;
pub mod migrate;
pub mod monitor;
pub mod netplan;
pub mod nettools;
pub mod network_guard;
pub mod node;
pub mod ops;
pub mod procs;
pub mod profiles;
pub mod repokeys;
pub mod report;
pub mod rollback;
pub mod scan;
pub mod schedule;
pub mod services;
pub mod smart;
pub mod software;
pub mod swap;
pub mod sys;
pub mod totp;
pub mod trend;
pub mod tui;
pub mod tui_care;
pub mod tui_fixes;
pub mod tui_jobs;
pub mod tui_theme;
pub mod tui_tools;
pub mod tui_updates;
pub mod tune;
pub mod unattended;
pub mod updates;
pub mod web;
pub mod wireguard;
pub mod wizard;

pub use profiles::{Profile, Rule};
pub use scan::{HostScan, scan_host};

pub fn build_plan(profile: &Profile, scan: &HostScan) -> Vec<Recommendation> {
    candidates(profile, scan)
        .into_iter()
        .filter(|r| scan.conflicts.reason(&r.key).is_none())
        .collect()
}

fn candidates(profile: &Profile, scan: &HostScan) -> Vec<Recommendation> {
    if !scan.supported_platform {
        return Vec::new();
    }
    let mut plan = Vec::new();
    for rule in &profile.rules {
        if !scan.unmet_evidence(&rule.requires).is_empty() {
            continue;
        }
        let Some(observed) = scan.sysctls.get(&rule.key) else {
            continue;
        };
        let Ok(current) = observed.parse::<i64>() else {
            continue;
        };
        let Ok(target) = rule.value.parse::<i64>() else {
            continue;
        };
        if rule.requires_listen_overflow {
            let pressured: Vec<_> = scan
                .listener_queues
                .iter()
                .filter(|l| {
                    l.at_capacity()
                        && l.backlog_limit as i64 == current
                        && l.process.is_some()
                        && l.pid.is_some()
                })
                .collect();
            let overflow = scan.listen_overflow_delta.unwrap_or(0);
            if current < target && overflow > 0 && !pressured.is_empty() {
                plan.push(recommendation(
                    rule,
                    observed,
                    &format!(
                        "{}; TcpExt.ListenOverflows delta={overflow}/500ms; candidates: {}",
                        rule.key,
                        pressured
                            .iter()
                            .map(|l| l.attribution())
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                ));
            }
        } else if current != target {
            plan.push(recommendation(
                rule,
                observed,
                &format!(
                    "Current value of {} was read from /proc/sys; the supported range was checked.",
                    rule.key
                ),
            ));
        }
    }
    for check in &profile.checks {
        if !scan.unmet_evidence(&check.requires).is_empty() {
            continue;
        }
        let nvme_only = check.requires.iter().any(|r| r == "nvme");
        match check.interface.as_str() {
            "cpu-governor" => {
                for (cpu, current) in &scan.cpu_governors {
                    if scan
                        .cpu_governor_options
                        .get(cpu)
                        .is_some_and(|options| options.iter().any(|v| v == &check.target))
                        && current != &check.target
                    {
                        plan.push(Recommendation::from_check(
                            check,
                            format!("cpu:{cpu}"),
                            current.clone(),
                            check.target.clone(),
                            format!("{cpu}: mode is listed in scaling_available_governors"),
                        ));
                    }
                }
            }
            "io-scheduler" => {
                for (device, options) in &scan.io_scheduler_options {
                    if nvme_only && !device.starts_with("nvme") {
                        continue;
                    }
                    // Loop, RAM and compressed-RAM devices are not real disks.
                    if ["loop", "ram", "zram"]
                        .iter()
                        .any(|p| device.starts_with(p))
                    {
                        continue;
                    }
                    let Some(rotational) = scan.disk_rotational.get(device) else {
                        continue;
                    };
                    let target = if *rotational { "mq-deadline" } else { "none" };
                    let current = scan.io_schedulers.get(device).cloned().unwrap_or_default();
                    if !current.is_empty()
                        && options.iter().any(|v| v == target)
                        && current != target
                    {
                        plan.push(Recommendation::from_check(
                            check,
                            format!("block:{device}"),
                            current,
                            target.into(),
                            format!(
                                "Device {device}; available schedulers: {}",
                                options.join(", ")
                            ),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    plan
}

fn recommendation(rule: &Rule, current: &str, evidence: &str) -> Recommendation {
    Recommendation {
        id: rule.id.clone(),
        key: rule.key.clone(),
        current: current.into(),
        proposed: rule.value.clone(),
        summary: rule.summary.clone(),
        expected_effect: rule.expected_effect.clone(),
        risk: rule.risk.clone(),
        reboot_required: rule.reboot_required,
        service_restart: rule.service_restart.clone(),
        evidence: evidence.into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Recommendation {
    pub id: String,
    /// Allowlisted sysctl key, `cpu:cpuN`, or `block:<device>`; never a raw path.
    pub key: String,
    pub current: String,
    pub proposed: String,
    pub summary: String,
    pub expected_effect: String,
    pub risk: String,
    pub reboot_required: bool,
    pub service_restart: Option<String>,
    pub evidence: String,
}
impl Recommendation {
    fn from_check(
        check: &profiles::ProfileCheck,
        key: String,
        current: String,
        proposed: String,
        evidence: String,
    ) -> Self {
        let suffix = key
            .strip_prefix("cpu:")
            .or_else(|| key.strip_prefix("block:"))
            .unwrap_or("setting");
        Self {
            id: format!("low-latency.{}.{suffix}", check.id),
            key,
            current,
            proposed,
            summary: check.summary.clone(),
            expected_effect: if check.expected_effect.is_empty() {
                check.vm_note.clone()
            } else {
                check.expected_effect.clone()
            },
            risk: check.risk.clone(),
            reboot_required: check.reboot_required,
            service_restart: None,
            evidence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn web_rule_requires_observed_queue_overflow() {
        let profile = profiles::builtin("web").unwrap();
        let mut scan = HostScan::default();
        scan.sysctls
            .insert("net.core.somaxconn".into(), "128".into());
        scan.supported_platform = true;
        scan.listener_queues.push(crate::scan::ListenerQueue {
            address: "0.0.0.0".into(),
            port: 443,
            queued: 128,
            backlog_limit: 128,
            process: Some("nginx".into()),
            pid: Some(321),
        });
        assert!(build_plan(&profile, &scan).is_empty());
        scan.listen_overflow_delta = Some(3);
        assert_eq!(build_plan(&profile, &scan).len(), 1);
        scan.listener_queues[0].backlog_limit = 64;
        assert!(build_plan(&profile, &scan).is_empty());
        scan.listener_queues[0].backlog_limit = 128;
        scan.listener_queues[0].pid = None;
        assert!(build_plan(&profile, &scan).is_empty());
    }

    #[test]
    fn low_latency_plan_only_offers_supported_sysfs_controls() {
        let profile = profiles::builtin("low-latency").unwrap();
        let mut scan = HostScan {
            supported_platform: true,
            ..HostScan::default()
        };
        scan.sysctls.insert("vm.swappiness".into(), "60".into());
        scan.cpu_governors.insert("cpu0".into(), "powersave".into());
        scan.cpu_governor_options.insert(
            "cpu0".into(),
            vec!["powersave".into(), "performance".into()],
        );
        scan.io_schedulers
            .insert("vda".into(), "mq-deadline".into());
        scan.io_scheduler_options
            .insert("vda".into(), vec!["none".into(), "mq-deadline".into()]);
        scan.disk_rotational.insert("vda".into(), false);
        let plan = build_plan(&profile, &scan);
        assert!(plan.iter().any(|r| r.key == "vm.swappiness"));
        assert!(plan.iter().any(|r| r.key == "cpu:cpu0"));
        assert!(plan.iter().any(|r| r.key == "block:vda"));
        assert!(!plan.iter().any(|r| r.key.contains("irq")));
    }

    fn node_host() -> HostScan {
        let mut scan = HostScan {
            supported_platform: true,
            ..HostScan::default()
        };
        scan.sysctls.insert("vm.swappiness".into(), "60".into());
        scan.cpu_governors.insert("cpu0".into(), "powersave".into());
        scan.cpu_governor_options.insert(
            "cpu0".into(),
            vec!["powersave".into(), "performance".into()],
        );
        for dev in ["nvme0n1", "sda"] {
            scan.io_schedulers.insert(dev.into(), "mq-deadline".into());
            scan.io_scheduler_options
                .insert(dev.into(), vec!["none".into(), "mq-deadline".into()]);
            scan.disk_rotational.insert(dev.into(), dev == "sda");
        }
        scan
    }

    #[test]
    fn validator_base_applies_nothing_without_evidence() {
        let profile = profiles::builtin("validator-base").unwrap();
        let mut scan = node_host();
        scan.virtualization = Some("kvm".into());
        let plan = build_plan(&profile, &scan);
        assert!(
            !plan.iter().any(|r| r.key == "vm.swappiness"),
            "no swap pressure"
        );
        assert!(
            !plan.iter().any(|r| r.key.starts_with("cpu:")),
            "virtual host"
        );
        let preview = report::render_profile(&profile, &scan, &plan);
        assert!(preview.contains("Required evidence is missing: swap-pressure"));
        assert!(preview.contains("Required evidence is missing: bare-metal"));
    }

    #[test]
    fn validator_base_uses_evidence_when_it_exists() {
        let profile = profiles::builtin("validator-base").unwrap();
        let mut scan = node_host();
        scan.swap_total_kib = Some(1000);
        scan.swap_free_kib = Some(400);
        scan.pswpin_delta = Some(12);
        let plan = build_plan(&profile, &scan);
        assert!(plan.iter().any(|r| r.key == "vm.swappiness"));
        assert!(
            plan.iter().any(|r| r.key == "cpu:cpu0"),
            "bare metal governor"
        );
        assert!(plan.iter().any(|r| r.key == "block:nvme0n1"));
        assert!(
            !plan.iter().any(|r| r.key == "block:sda"),
            "only NVMe devices are touched by this profile"
        );
        scan.pswpin_delta = Some(0);
        assert!(
            !build_plan(&profile, &scan)
                .iter()
                .any(|r| r.key == "vm.swappiness")
        );
    }

    #[test]
    fn ethereum_node_extends_validator_base_and_unknown_evidence_fails_closed() {
        let base = profiles::builtin("validator-base").unwrap();
        let node = profiles::builtin("ethereum-node").unwrap();
        assert_eq!(node.rules.len(), base.rules.len());
        assert_eq!(node.checks.len(), base.checks.len());
        assert!(!HostScan::default().evidence("made-up"));
    }

    #[test]
    fn database_and_file_profiles_need_a_running_service() {
        for (profile_id, process, port) in [("database", "postgres", 5432), ("files", "smbd", 445)]
        {
            let profile = profiles::builtin(profile_id).unwrap();
            let mut scan = node_host();
            let idle = build_plan(&profile, &scan);
            assert!(
                !idle.iter().any(|r| r.key.starts_with("block:")),
                "{profile_id}: no service"
            );
            let preview = report::render_profile(&profile, &scan, &idle);
            assert!(preview.contains("Required evidence is missing"));
            scan.listener_queues.push(crate::scan::ListenerQueue {
                address: "0.0.0.0".into(),
                port,
                queued: 0,
                backlog_limit: 128,
                process: Some(process.into()),
                pid: Some(77),
            });
            let busy = build_plan(&profile, &scan);
            assert!(
                busy.iter().any(|r| r.key == "block:nvme0n1"),
                "{profile_id}: service running"
            );
        }
    }

    #[test]
    fn database_swappiness_needs_both_a_database_and_swap_pressure() {
        let profile = profiles::builtin("database").unwrap();
        let mut scan = node_host();
        scan.swap_total_kib = Some(1000);
        scan.swap_free_kib = Some(100);
        scan.pswpin_delta = Some(5);
        assert!(
            !build_plan(&profile, &scan)
                .iter()
                .any(|r| r.key == "vm.swappiness")
        );
        scan.listener_queues.push(crate::scan::ListenerQueue {
            address: "127.0.0.1".into(),
            port: 5432,
            queued: 0,
            backlog_limit: 128,
            process: Some("postgres".into()),
            pid: Some(5),
        });
        assert!(
            build_plan(&profile, &scan)
                .iter()
                .any(|r| r.key == "vm.swappiness")
        );
    }
}
