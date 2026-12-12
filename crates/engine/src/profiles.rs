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
    pub vm_note: String,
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
    if p.version != 1 {
        anyhow::bail!("Неподдерживаемая версия профиля");
    }
    for r in &p.rules {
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
    for check in &p.checks {
        if !matches!(
            check.interface.as_str(),
            "cpu-governor" | "irq" | "hugepages" | "io-scheduler" | "network" | "swappiness"
        ) {
            anyhow::bail!("Недопустимая проверка профиля: {}", check.interface);
        }
    }
    Ok(p)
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
