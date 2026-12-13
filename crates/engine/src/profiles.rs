use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub version: u32,
    pub id: String,
    pub title: String,
    /// Built-in profile whose rules and checks come first. Only built-ins can be extended.
    #[serde(default)]
    pub extends: Option<String>,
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
    /// Evidence names that must all hold on this host. See `HostScan::evidence`.
    #[serde(default)]
    pub requires: Vec<String>,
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
    /// Evidence names that must all hold on this host. See `HostScan::evidence`.
    #[serde(default)]
    pub requires: Vec<String>,
}
pub fn builtin(id: &str) -> anyhow::Result<Profile> {
    let raw = match id {
        "web" => include_str!("../../../profiles/web.toml"),
        "database" => include_str!("../../../profiles/database.toml"),
        "blockchain" => include_str!("../../../profiles/blockchain.toml"),
        "low-latency" => include_str!("../../../profiles/low-latency.toml"),
        "files" => include_str!("../../../profiles/files.toml"),
        "validator-base" => include_str!("../../../profiles/validator-base.toml"),
        "ethereum-node" => include_str!("../../../profiles/ethereum-node.toml"),
        "unknown" | "common" => include_str!("../../../profiles/common.toml"),
        _ => anyhow::bail!("Unknown profile: {id}"),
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
        anyhow::bail!("Invalid profile name");
    }
    for directory in directories {
        let path = directory.join(format!("{id}.toml"));
        match std::fs::read_to_string(&path) {
            Ok(contents) => {
                anyhow::ensure!(contents.len() <= 256 * 1024, "Profile is too large");
                return parse_profile(&contents);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => anyhow::bail!("Could not read profile {}: {error}", path.display()),
        }
    }
    builtin(id)
}

fn parse_profile(raw: &str) -> anyhow::Result<Profile> {
    let mut p: Profile = toml::from_str(raw)?;
    if let Some(base) = p.extends.clone() {
        anyhow::ensure!(base != p.id, "A profile cannot extend itself");
        let base = builtin(&base)?;
        anyhow::ensure!(
            base.extends.is_none(),
            "Profiles can be extended only one level deep"
        );
        let mut rules = base.rules;
        rules.append(&mut p.rules);
        p.rules = rules;
        let mut checks = base.checks;
        checks.append(&mut p.checks);
        p.checks = checks;
        let mut sources = base.sources;
        sources.append(&mut p.sources);
        p.sources = sources;
    }
    if !matches!(p.version, 1 | 2) {
        anyhow::bail!("Unsupported profile version");
    }
    let mut ids = std::collections::HashSet::new();
    for name in p
        .rules
        .iter()
        .flat_map(|r| &r.requires)
        .chain(p.checks.iter().flat_map(|c| &c.requires))
    {
        anyhow::ensure!(
            crate::scan::KNOWN_EVIDENCE.contains(&name.as_str()),
            "Unknown evidence requirement: {name}"
        );
    }
    for r in &p.rules {
        anyhow::ensure!(ids.insert(&r.id), "Duplicate setting {}", r.id);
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
            anyhow::bail!("Invalid setting key: {}", r.key);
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
            "Duplicate check {}",
            check.id
        );
        if matches!(check.interface.as_str(), "cpu-governor" | "io-scheduler") {
            anyhow::ensure!(
                check.id == check.interface,
                "ID does not match the interface"
            );
            if check.interface == "cpu-governor" {
                crate::tune::validate_action(&crate::tune::Action::CpuGovernor {
                    cpu: "cpu0".into(),
                    value: check.target.clone(),
                })?;
            } else {
                anyhow::ensure!(check.target == "auto", "The scheduler check requires auto");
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
            "cpu-governor"
                | "irq"
                | "hugepages"
                | "io-scheduler"
                | "network"
                | "swappiness"
                | "thp"
        ) {
            anyhow::bail!("Invalid profile check: {}", check.interface);
        }
    }
    Ok(p)
}

fn validate_details(id: &str, fields: [&str; 6]) -> anyhow::Result<()> {
    anyhow::ensure!(
        fields.iter().all(|v| !v.trim().is_empty()),
        "Incomplete description of setting {id}"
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
            "validator-base",
            "ethereum-node",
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
