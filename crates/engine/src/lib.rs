pub mod apply;
pub mod audit;
pub mod bench;
pub mod kernel_builder;
pub mod network_guard;
pub mod profiles;
pub mod report;
pub mod rollback;
pub mod scan;
pub mod tui;
pub mod tune;

pub use profiles::{Profile, Rule};
pub use scan::{HostScan, scan_host};

pub fn build_plan(profile: &Profile, scan: &HostScan) -> Vec<Recommendation> {
    if !scan.supported_platform {
        return Vec::new();
    }
    profile
        .rules
        .iter()
        .filter_map(|rule| {
            let observed = scan.sysctls.get(&rule.key)?;
            let current = observed.parse::<i64>().ok()?;
            let target = rule.value.parse::<i64>().ok()?;
            let overflow = scan.listen_overflow_delta.unwrap_or(0);
            let pressured: Vec<_> = scan.listener_queues.iter()
                .filter(|listener| listener.at_capacity() && listener.backlog_limit as i64 == current && listener.process.is_some() && listener.pid.is_some())
                .collect();
            if current < target && overflow > 0 && !pressured.is_empty() {
                Some(Recommendation {
                    id: rule.id.clone(),
                    key: rule.key.clone(),
                    current: observed.clone(),
                    proposed: rule.value.clone(),
                    summary: rule.summary.clone(),
                    expected_effect: rule.expected_effect.clone(),
                    risk: format!("{} Очередь приложения может иметь собственный меньший предел. Проверьте настройку приложения и перезапустите службу; если её предел ниже нового значения, увеличение не поможет.", rule.risk),
                    reboot_required: rule.reboot_required,
                    service_restart: rule.service_restart.clone(),
                    evidence: format!("{key}={current}; TcpExtListenOverflows delta={overflow}/500ms; кандидаты: {listeners}", key=rule.key, listeners=pressured.iter().map(|item| item.attribution()).collect::<Vec<_>>().join("; ")),
                })
            } else {
                None
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Recommendation {
    pub id: String,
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
}
