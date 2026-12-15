//! Texts that describe the purposes, plans and audit findings, in English and Russian. They
//! live in `profiles/about.json`, which the terminal interface reads here and the `twc` client
//! includes as it is, so the two cannot say different things.
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Debug, Deserialize)]
pub struct Text {
    pub en: String,
    pub ru: String,
}

#[derive(Debug, Deserialize)]
pub struct Purpose {
    pub id: String,
    pub title: Text,
    pub about: Text,
    /// What Tunewright looks at for this purpose.
    pub looks: Vec<Text>,
    #[serde(default)]
    pub warning: Option<Text>,
}

#[derive(Debug, Deserialize)]
pub struct Step {
    pub step: Text,
    pub note: Text,
}

#[derive(Debug, Deserialize)]
pub struct Finding {
    pub title: String,
    pub why: String,
}

#[derive(Debug, Deserialize)]
pub struct FindingText {
    pub en: Finding,
    pub ru: Finding,
}

#[derive(Debug, Deserialize)]
pub struct About {
    pub purposes: Vec<Purpose>,
    pub flow: Vec<Step>,
    pub safety: Text,
    pub evidence: BTreeMap<String, Text>,
    pub reasons: BTreeMap<String, Text>,
    /// By the ID of an audit finding.
    pub audit: BTreeMap<String, FindingText>,
    /// Russian for the English sentences of the profiles and the plan.
    pub ru: BTreeMap<String, String>,
}

pub static ABOUT: LazyLock<About> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../profiles/about.json"))
        .expect("profiles/about.json is checked by the tests")
});

#[cfg(test)]
mod tests {
    use super::*;

    /// A new sentence in a profile must get its translation at the same time.
    #[test]
    fn everything_the_profiles_say_has_a_translation() {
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
            let p = crate::profiles::builtin(id).unwrap();
            let rules = p.rules.iter().flat_map(|r| {
                [
                    &r.summary,
                    &r.expected_effect,
                    &r.risk,
                    &r.support,
                    &r.avoid_when,
                ]
            });
            let checks = p.checks.iter().flat_map(|c| {
                [
                    &c.summary,
                    &c.expected_effect,
                    &c.risk,
                    &c.support,
                    &c.avoid_when,
                    &c.vm_note,
                    &c.area,
                ]
            });
            for text in rules.chain(checks).filter(|t| !t.is_empty()) {
                assert!(ABOUT.ru.contains_key(text), "{id}: no Russian for {text}");
            }
        }
    }

    #[test]
    fn every_purpose_and_finding_is_described() {
        let ids: Vec<_> = ABOUT.purposes.iter().map(|p| p.id.as_str()).collect();
        for (title, id) in crate::wizard::PURPOSES {
            let purpose = ABOUT.purposes.iter().find(|p| p.id == id).unwrap();
            assert_eq!(purpose.title.en, title);
        }
        assert_eq!(ids.len(), crate::wizard::PURPOSES.len());
        for id in crate::audit::IDS {
            assert!(ABOUT.audit.contains_key(id), "no text for {id}");
        }
        assert_eq!(ABOUT.audit.len(), crate::audit::IDS.len());
        for evidence in crate::scan::KNOWN_EVIDENCE {
            assert!(ABOUT.evidence.contains_key(evidence), "{evidence}");
        }
    }
}
