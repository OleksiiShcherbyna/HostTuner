//! Non-interactive apply: consent given as explicit words and an optional pinned plan.
use crate::Recommendation;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunConfig {
    pub profile: String,
    /// Consent words, the same ones that are typed in the interactive flow.
    #[serde(default)]
    pub consent: Vec<String>,
    /// Lines from `ht plan --dry-run --lines`. When set, the plan must match them exactly.
    #[serde(default)]
    pub expect_plan: Vec<String>,
}

impl RunConfig {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(text.len() <= 64 * 1024, "The config file is too large");
        let config: Self = toml::from_str(text)?;
        anyhow::ensure!(
            !config.profile.is_empty()
                && config
                    .profile
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "Invalid profile name"
        );
        Ok(config)
    }
}

/// One stable line per change, used to pin a reviewed plan.
pub fn plan_lines(plan: &[Recommendation]) -> Vec<String> {
    let mut lines: Vec<String> = plan
        .iter()
        .map(|r| format!("{} {} -> {}", r.key, r.current, r.proposed))
        .collect();
    lines.sort();
    lines
}

/// Checks the consent words against the plan. Returns whether a reboot was consented to.
pub fn check_consent(plan: &[Recommendation], words: &[String]) -> anyhow::Result<bool> {
    anyhow::ensure!(
        words.iter().any(|w| w == "APPLY"),
        "Consent is missing: pass --consent APPLY (the plan is only shown, nothing was changed)"
    );
    for w in words {
        anyhow::ensure!(
            matches!(w.as_str(), "APPLY" | "WITH REBOOT"),
            "Unknown consent word {w:?}"
        );
    }
    let reboot_needed = plan.iter().any(|r| r.reboot_required);
    let reboot_given = words.iter().any(|w| w == "WITH REBOOT");
    anyhow::ensure!(
        !reboot_needed || reboot_given,
        "Some settings need a manual reboot; separate consent is required: --consent \"WITH REBOOT\""
    );
    Ok(reboot_given)
}

pub fn check_pinned(plan: &[Recommendation], expected: &[String]) -> anyhow::Result<()> {
    if expected.is_empty() {
        return Ok(());
    }
    let mut want = expected.to_vec();
    want.sort();
    let have = plan_lines(plan);
    anyhow::ensure!(
        want == have,
        "The plan on this host differs from the pinned plan.\n  pinned: {}\n  now:    {}\nNothing was changed. Review the new plan and pin it again.",
        want.join("; "),
        have.join("; ")
    );
    Ok(())
}

pub fn render_dry_run(plan: &[Recommendation]) -> String {
    let mut out =
        String::from("Dry run: nothing is changed. Applying this plan would do exactly this:\n\n");
    if plan.is_empty() {
        out.push_str("No changes.\n");
        return out;
    }
    for r in plan {
        out.push_str(&format!("  {}\n", crate::apply::describe_change(r)));
    }
    out.push_str("\nTo pin this plan for unattended use, put these lines in `expect_plan`:\n");
    for l in plan_lines(plan) {
        out.push_str(&format!("  \"{l}\",\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(key: &str, reboot: bool) -> Recommendation {
        Recommendation {
            id: "low-latency.swappiness".into(),
            key: key.into(),
            current: "60".into(),
            proposed: "10".into(),
            summary: String::new(),
            expected_effect: String::new(),
            risk: String::new(),
            reboot_required: reboot,
            service_restart: None,
            evidence: String::new(),
        }
    }

    #[test]
    fn consent_needs_apply_and_a_separate_word_for_reboot() {
        let plan = [rec("vm.swappiness", false)];
        assert!(check_consent(&plan, &[]).is_err());
        assert!(check_consent(&plan, &["yes".into()]).is_err());
        assert!(!check_consent(&plan, &["APPLY".into()]).unwrap());
        let reboot = [rec("vm.swappiness", true)];
        assert!(check_consent(&reboot, &["APPLY".into()]).is_err());
        assert!(check_consent(&reboot, &["APPLY".into(), "WITH REBOOT".into()]).unwrap());
    }

    #[test]
    fn a_pinned_plan_must_match_exactly() {
        let plan = [rec("vm.swappiness", false)];
        assert!(check_pinned(&plan, &[]).is_ok());
        assert!(check_pinned(&plan, &["vm.swappiness 60 -> 10".into()]).is_ok());
        let err = check_pinned(&plan, &["vm.swappiness 60 -> 1".into()]).unwrap_err();
        assert!(err.to_string().contains("differs"));
    }

    #[test]
    fn config_rejects_unknown_keys_and_bad_names() {
        assert!(RunConfig::parse("profile = \"web\"\nconsent = [\"APPLY\"]\n").is_ok());
        assert!(RunConfig::parse("profile = \"../x\"").is_err());
        assert!(RunConfig::parse("profile = \"web\"\nforce = true").is_err());
    }

    #[test]
    fn dry_run_lists_files_and_the_undo_path() {
        let text = render_dry_run(&[rec("vm.swappiness", false)]);
        assert!(
            text.contains("proc/sys/vm/swappiness")
                && text.contains("91-tunewright-low-latency.conf")
        );
        assert!(text.contains("ht rollback"));
        assert!(render_dry_run(&[]).contains("No changes"));
    }
}
