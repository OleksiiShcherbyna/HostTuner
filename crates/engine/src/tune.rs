//! Safe typed tuning actions. Mutating actions are intentionally not implemented in phase 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Sysctl { key: String, value: String },
}
pub fn validate_action(action: &Action) -> anyhow::Result<()> {
    match action {
        Action::Sysctl { key, value }
            if key == "net.core.somaxconn"
                && value.parse::<u32>().is_ok_and(|v| (1..=65535).contains(&v)) =>
        {
            Ok(())
        }
        _ => anyhow::bail!("Недопустимое действие настройки"),
    }
}
