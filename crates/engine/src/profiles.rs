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

/// Parses and fully validates profile text exactly as `ht plan` would, for `ht profile check`.
pub fn check_text(raw: &str) -> anyhow::Result<Profile> {
    anyhow::ensure!(raw.len() <= 256 * 1024, "Profile is too large");
    parse_profile(raw)
}

/// Says what each rule and check does on this host, without changing anything.
pub fn explain(p: &Profile, scan: &crate::HostScan) -> String {
    let mut out = format!(
        "Profile `{}` ({}), version {}{}\n",
        p.id,
        p.title,
        p.version,
        p.extends
            .as_ref()
            .map(|b| format!(", extends `{b}`"))
            .unwrap_or_default()
    );
    out.push_str(&format!(
        "{} rules, {} checks, {} sources\n\n",
        p.rules.len(),
        p.checks.len(),
        p.sources.len()
    ));
    let state = |requires: &[String]| {
        let unmet = scan.unmet_evidence(requires);
        if unmet.is_empty() {
            "can apply here".to_owned()
        } else {
            format!("inactive here: needs {}", unmet.join(", "))
        }
    };
    for r in &p.rules {
        out.push_str(&format!(
            "  rule  {:<28} {} = {}  [{}]\n",
            r.id,
            r.key,
            r.value,
            state(&r.requires)
        ));
    }
    for c in &p.checks {
        out.push_str(&format!(
            "  check {:<28} {} -> {}  [{}]\n",
            c.id,
            c.interface,
            c.target,
            state(&c.requires)
        ));
    }
    if p.sources.is_empty() {
        out.push_str("\nNote: the profile lists no sources. A setting without a source is hard to justify.\n");
    }
    if builtin(&p.id).is_ok() && p.extends.is_none() {
        out.push_str("\nNote: this id is a built-in profile; a file in /etc/hosttuner/profiles/ replaces it.\n");
    }
    out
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
    /// Whatever a template may do, it stays small: two runtime sysctls and the governor and
    /// scheduler, each only until reboot, each with its reason, source and risk written out.
    #[test]
    fn every_template_is_runtime_only_and_explained() {
        for id in [
            "web",
            "database",
            "low-latency",
            "files",
            "validator-base",
            "ethereum-node",
        ] {
            let p = builtin(id).unwrap();
            for r in &p.rules {
                assert!(!r.reboot_required, "{id}/{}", r.id);
                assert!(r.source.starts_with("https://"), "{id}/{}", r.id);
                assert!(
                    !r.risk.is_empty() && !r.avoid_when.is_empty(),
                    "{id}/{}",
                    r.id
                );
            }
            for c in &p.checks {
                assert!(!c.risk.is_empty(), "{id}/{}", c.id);
                if matches!(c.interface.as_str(), "hugepages" | "thp" | "irq") {
                    assert_eq!(c.target, "observe", "{id}/{} only looks", c.id);
                }
            }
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

#[cfg(test)]
mod check_tests {
    use super::*;

    #[test]
    fn check_accepts_builtins_and_rejects_unknown_keys_and_evidence() {
        let raw = include_str!("../../../profiles/low-latency.toml");
        assert!(check_text(raw).is_ok());
        assert!(check_text("version = 2\nid = \"x\"\ntitle = \"X\"\nfoo = 1\n").is_err());
        let bad = raw.replace("rules = [", "rules = [\n  { id = \"x.y\", key = \"vm.dirty_ratio\", value = \"5\", summary = \"s\", expected_effect = \"e\", risk = \"r\" },");
        assert!(
            check_text(&bad).is_err(),
            "a key outside the allow-list is refused"
        );
    }

    #[test]
    fn explain_names_inactive_rules() {
        let p = builtin("low-latency").unwrap();
        let text = explain(&p, &crate::HostScan::default());
        assert!(text.contains("rule") && text.contains("low-latency.swappiness"));
    }
}
