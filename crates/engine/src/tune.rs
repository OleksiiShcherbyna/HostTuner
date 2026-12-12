//! Safe typed tuning actions; every mutation is an allowlisted sysctl/sysfs operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Sysctl { key: String, value: String },
    CpuGovernor { cpu: String, value: String },
    IoScheduler { device: String, value: String },
}
pub fn validate_action(action: &Action) -> anyhow::Result<()> {
    match action {
        Action::Sysctl { key, value }
            if key == "net.core.somaxconn"
                && value.parse::<u32>().is_ok_and(|v| (1..=65535).contains(&v)) =>
        {
            Ok(())
        }
        Action::CpuGovernor { cpu, value }
            if valid_indexed_name(cpu, "cpu")
                && matches!(
                    value.as_str(),
                    "performance" | "powersave" | "schedutil" | "ondemand" | "conservative"
                ) =>
        {
            Ok(())
        }
        Action::IoScheduler { device, value }
            if valid_device(device)
                && matches!(
                    value.as_str(),
                    "none" | "mq-deadline" | "bfq" | "kyber" | "deadline" | "noop"
                ) =>
        {
            Ok(())
        }
        Action::Sysctl { key, value }
            if key == "vm.swappiness" && value.parse::<u32>().is_ok_and(|v| v <= 100) =>
        {
            Ok(())
        }
        _ => anyhow::bail!("Недопустимое действие настройки"),
    }
}

fn valid_indexed_name(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
fn valid_device(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}
