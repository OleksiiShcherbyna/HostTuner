use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub version: u32,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub checks: Vec<ProfileCheck>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileCheck {
    pub id: String,
    pub area: String,
    pub interface: String,
    pub target: String,
    pub summary: String,
    pub risk: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub support: String,
    #[serde(default)]
    pub avoid_when: String,
    pub vm_note: String,
    #[serde(default)]
    pub expected_effect: String,
    #[serde(default)]
    pub reboot_required: bool,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub key: String,
    pub value: String,
    pub summary: String,
    pub expected_effect: String,
    pub risk: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub support: String,
    #[serde(default)]
    pub avoid_when: String,
    #[serde(default)]
    pub reboot_required: bool,
    #[serde(default)]
    pub service_restart: Option<String>,
    #[serde(default)]
    pub requires_listen_overflow: bool,
}
pub fn builtin(id: &str) -> anyhow::Result<Profile> {
    let raw = match id {
        "web" => include_str!("../../../profiles/web.toml"),
        "database" => include_str!("../../../profiles/database.toml"),
        "blockchain" => include_str!("../../../profiles/blockchain.toml"),
        "low-latency" => include_str!("../../../profiles/low-latency.toml"),
        "files" => include_str!("../../../profiles/files.toml"),
        "unknown" | "common" => include_str!("../../../profiles/common.toml"),
        _ => anyhow::bail!("Неизвестный профиль: {id}"),
    };
    parse_profile(raw)
}

/// Load a TOML profile from an administrator-provided directory, then fall back
/// to the shipped baseline. Profile identifiers cannot contain path syntax.
pub fn load(id: &str, directories: &[std::path::PathBuf]) -> anyhow::Result<Profile> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        anyhow::bail!("Недопустимое имя профиля");
    }
    for directory in directories {
        let path = directory.join(format!("{id}.toml"));
        match std::fs::read_to_string(&path) {
            Ok(contents) => {
                anyhow::ensure!(contents.len() <= 256 * 1024, "Профиль слишком большой");
                return parse_profile(&contents);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => anyhow::bail!("Не удалось прочитать профиль {}: {error}", path.display()),
        }
    }
    builtin(id)
}

fn parse_profile(raw: &str) -> anyhow::Result<Profile> {
    let p: Profile = toml::from_str(raw)?;
    if !matches!(p.version, 1 | 2) {
        anyhow::bail!("Неподдерживаемая версия профиля");
    }
    let mut ids = std::collections::HashSet::new();
    for r in &p.rules {
        anyhow::ensure!(ids.insert(&r.id), "Повтор настройки {}", r.id);
        if p.version == 2 {
            validate_details(
                &r.id,
                [
                    &r.summary,
                    &r.expected_effect,
                    &r.risk,
                    &r.source,
                    &r.support,
                    &r.avoid_when,
                ],
            )?;
        }
        let valid = match r.key.as_str() {
            "net.core.somaxconn" => r.id == "web.listen-backlog" && r.requires_listen_overflow,
            "vm.swappiness" => r.id == "low-latency.swappiness" && !r.requires_listen_overflow,
            _ => false,
        };
        if !valid {
            anyhow::bail!("Недопустимый ключ настройки: {}", r.key);
        }
        crate::tune::validate_action(&crate::tune::Action::Sysctl {
            key: r.key.clone(),
            value: r.value.clone(),
        })?;
    }
    let mut interfaces = std::collections::HashSet::new();
    for check in &p.checks {
        anyhow::ensure!(
            ids.insert(&check.id) && interfaces.insert(&check.interface),
            "Повтор проверки {}",
            check.id
        );
        if matches!(check.interface.as_str(), "cpu-governor" | "io-scheduler") {
            anyhow::ensure!(
                check.id == check.interface,
                "Идентификатор не совпадает с интерфейсом"
            );
            if check.interface == "cpu-governor" {
                crate::tune::validate_action(&crate::tune::Action::CpuGovernor {
                    cpu: "cpu0".into(),
                    value: check.target.clone(),
                })?;
            } else {
                anyhow::ensure!(check.target == "auto", "Для планировщика требуется auto");
            }
            if p.version == 2 {
                validate_details(
                    &check.id,
                    [
                        &check.summary,
                        &check.expected_effect,
                        &check.risk,
                        &check.source,
                        &check.support,
                        &check.avoid_when,
                    ],
                )?;
            }
        }
        if !matches!(
            check.interface.as_str(),
            "cpu-governor" | "irq" | "hugepages" | "io-scheduler" | "network" | "swappiness"
        ) {
            anyhow::bail!("Недопустимая проверка профиля: {}", check.interface);
        }
    }
    Ok(p)
}

fn validate_details(id: &str, fields: [&str; 6]) -> anyhow::Result<()> {
    anyhow::ensure!(
        fields.iter().all(|v| !v.trim().is_empty()),
        "Неполное описание настройки {id}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_builtins_are_valid() {
        for id in [
            "common",
            "web",
            "database",
            "blockchain",
            "low-latency",
            "files",
        ] {
            builtin(id).unwrap();
        }
    }
    #[test]
    fn v2_requires_descriptions_and_rejects_duplicates() {
        let raw = include_str!("../../../profiles/web.toml");
        assert!(parse_profile(&raw.replace("support =", "unknown =")).is_err());
        assert!(
            parse_profile(&raw.replace(
                "source = \"https://docs.kernel.org/networking/ip-sysctl.html\"",
                "source = \"\""
            ))
            .is_err()
        );
        let (_, rule) = raw.split_once("[[rules]]").unwrap();
        assert!(parse_profile(&format!("{raw}\n[[rules]]{rule}")).is_err());
        assert!(parse_profile(&raw.replace("version = 2", "version = 1")).is_ok());
    }

    #[test]
    fn rejects_unknown_fields() {
        assert!(toml::from_str::<Profile>("version=1\nid='x'\ntitle='x'\ncommand='rm'\n").is_err());
    }

    #[test]
    fn loads_external_toml_and_rejects_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("custom.toml"),
            "version=1\nid='custom'\ntitle='Custom'\nrules=[]\n",
        )
        .unwrap();
        let profile = load("custom", &[dir.path().to_owned()]).unwrap();
        assert_eq!(profile.id, "custom");
        assert!(load("../custom", &[dir.path().to_owned()]).is_err());
    }
}
