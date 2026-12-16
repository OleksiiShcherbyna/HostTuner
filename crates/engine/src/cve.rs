//! Which waiting security update to install first. The CVE numbers come from the changelog of
//! the new package, fetched by apt from the distribution's own server; the list of vulnerabilities
//! that are already being used in attacks is CISA's public catalogue (KEV), downloaded whole, so
//! nothing about this server is sent anywhere. Changes nothing.
use crate::updates::Package;
use anyhow::Result;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    process::{Command, Stdio},
};

const KEV_URL: &str =
    "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json";
/// One changelog is fetched per source package; more than this would take too long.
const LIMIT: usize = 250;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Advisory {
    /// Source package: one changelog covers all the packages built from it.
    pub source: String,
    pub packages: Vec<String>,
    pub old: String,
    pub new: String,
    /// The highest urgency of the newer changelog entries.
    pub urgency: String,
    pub cves: Vec<String>,
    /// Those of `cves` that are in the KEV catalogue.
    pub exploited: Vec<String>,
    /// The changelog could not be read, so an empty `cves` says nothing.
    pub unread: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Priority {
    /// Most pressing first.
    pub advisories: Vec<Advisory>,
    /// False when the catalogue could not be downloaded: `exploited` is then unknown.
    pub catalogue: bool,
    /// Source packages left out because of the limit.
    pub skipped: usize,
}

/// `CVE-YYYY-NNNN` numbers in a text.
pub fn cve_ids(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (at, _) in text.match_indices("CVE-") {
        let rest = &text.as_bytes()[at + 4..];
        let digits = |from: usize| {
            rest.get(from..)
                .map_or(0, |r| r.iter().take_while(|b| b.is_ascii_digit()).count())
        };
        let number = digits(5);
        if digits(0) == 4 && rest.get(4) == Some(&b'-') && number >= 4 {
            found.insert(text[at..at + 4 + 5 + number].to_owned());
        }
    }
    found
}

/// Entries of a Debian changelog, newest first: version, urgency and the text of the entry.
pub fn entries(changelog: &str) -> Vec<(String, String, String)> {
    let mut list: Vec<(String, String, String)> = Vec::new();
    for line in changelog.lines() {
        // `name (version) suite; urgency=level` starts in the first column.
        let header = (!line.starts_with(char::is_whitespace))
            .then(|| line.split_once(" ("))
            .flatten()
            .and_then(|(_, rest)| rest.split_once(") "))
            .filter(|(_, rest)| rest.contains("urgency="));
        if let Some((version, rest)) = header {
            let urgency = rest
                .split_once("urgency=")
                .map_or("", |(_, u)| u)
                .split([' ', ',', ';'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            list.push((version.to_owned(), urgency, String::new()));
        } else if let Some(last) = list.last_mut() {
            last.2.push_str(line);
            last.2.push('\n');
        }
    }
    list
}

fn rank(urgency: &str) -> u8 {
    match urgency {
        "critical" => 5,
        "emergency" => 4,
        "high" => 3,
        "medium" => 2,
        "low" => 1,
        _ => 0,
    }
}

/// CVEs and urgency of the entries that are newer than the installed version.
pub fn since(
    changelog: &str,
    installed: &str,
    newer: &dyn Fn(&str, &str) -> bool,
) -> (BTreeSet<String>, String) {
    let mut cves = BTreeSet::new();
    let mut urgency = String::new();
    for (version, level, text) in entries(changelog) {
        if !newer(&version, installed) {
            break;
        }
        cves.extend(cve_ids(&text));
        if rank(&level) > rank(&urgency) {
            urgency = level;
        }
    }
    (cves, urgency)
}

pub fn catalogue_ids(json: &str) -> Option<BTreeSet<String>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let ids: BTreeSet<String> = value["vulnerabilities"]
        .as_array()?
        .iter()
        .filter_map(|v| v["cveID"].as_str().map(str::to_owned))
        .collect();
    (!ids.is_empty()).then_some(ids)
}

/// Used in attacks first, then urgency, then the number of CVEs.
pub fn order(list: &mut [Advisory]) {
    list.sort_by(|a, b| {
        (b.exploited.len(), rank(&b.urgency), b.cves.len())
            .cmp(&(a.exploited.len(), rank(&a.urgency), a.cves.len()))
            .then_with(|| a.source.cmp(&b.source))
    });
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .env("PAGER", "cat")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn dpkg_newer(version: &str, than: &str) -> bool {
    Command::new("dpkg")
        .args(["--compare-versions", version, "gt", than])
        .status()
        .is_ok_and(|s| s.success())
}

/// The source package of each installed package.
fn sources(names: &[&str]) -> BTreeMap<String, String> {
    let mut args = vec!["-W", "-f=${binary:Package} ${source:Package}\n"];
    args.extend(names);
    // dpkg-query fails if one name is unknown; what it printed for the others still counts.
    let text = Command::new("dpkg-query")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(binary, source)| {
            let binary = binary.split(':').next().unwrap_or(binary);
            (binary.to_owned(), source.to_owned())
        })
        .collect()
}

/// Groups the waiting security updates by source package.
pub fn group(packages: &[Package], source_of: &BTreeMap<String, String>) -> Vec<Advisory> {
    let mut groups: BTreeMap<String, Advisory> = BTreeMap::new();
    for p in packages.iter().filter(|p| p.security) {
        let name = p.name.split(':').next().unwrap_or(&p.name);
        let source = source_of.get(name).map_or(name, String::as_str);
        let entry = groups.entry(source.to_owned()).or_insert_with(|| Advisory {
            source: source.to_owned(),
            old: p.old.clone(),
            new: p.new.clone(),
            ..Default::default()
        });
        entry.packages.push(p.name.clone());
    }
    groups.into_values().collect()
}

/// Cuts the output of one `apt-get changelog a b c` into the changelog of each source. Old
/// entries can carry an earlier package name, so only a name that was asked for starts anew.
pub fn split(text: &str, sources: &BTreeSet<&str>) -> BTreeMap<String, String> {
    let mut parts: BTreeMap<String, String> = BTreeMap::new();
    let mut current = None;
    for line in text.lines() {
        if let Some((name, rest)) = line.split_once(" (")
            && rest.contains("urgency=")
            && sources.contains(name)
        {
            current = Some(name);
        }
        if let Some(name) = current {
            let part = parts.entry(name.to_owned()).or_default();
            part.push_str(line);
            part.push('\n');
        }
    }
    parts
}

/// Reads the changelogs in one apt call: apt loads its cache once, not once per package.
pub fn prioritize() -> Result<Priority> {
    let packages = crate::updates::available()?;
    let names: Vec<&str> = packages
        .iter()
        .filter(|p| p.security)
        .map(|p| p.name.as_str())
        .collect();
    let mut advisories = if names.is_empty() {
        Vec::new()
    } else {
        group(&packages, &sources(&names))
    };
    let skipped = advisories.len().saturating_sub(LIMIT);
    advisories.truncate(LIMIT);
    let targets: Vec<String> = advisories
        .iter()
        .filter_map(|a| Some(format!("{}={}", a.packages.first()?, a.new)))
        .collect();
    let mut logs = BTreeMap::new();
    if !targets.is_empty() {
        // A changelog that cannot be had makes apt end with an error after printing the rest.
        let out = Command::new("nice")
            .args(["timeout", "600", "apt-get", "changelog"])
            .args(&targets)
            .env("LC_ALL", "C")
            .env("PAGER", "cat")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        let wanted = advisories.iter().map(|a| a.source.as_str()).collect();
        logs = split(&String::from_utf8_lossy(&out.stdout), &wanted);
    }
    for a in &mut advisories {
        match logs.get(&a.source) {
            Some(text) => {
                let (cves, urgency) = since(text, &a.old, &dpkg_newer);
                a.urgency = urgency;
                a.cves = cves.into_iter().collect();
            }
            None => a.unread = true,
        }
    }
    let catalogue = (!advisories.is_empty())
        .then(|| output("curl", &["-sSfL", "--max-time", "60", KEV_URL]))
        .flatten()
        .and_then(|t| catalogue_ids(&t));
    if let Some(known) = &catalogue {
        for a in &mut advisories {
            a.exploited = a
                .cves
                .iter()
                .filter(|c| known.contains(*c))
                .cloned()
                .collect();
        }
    }
    order(&mut advisories);
    Ok(Priority {
        catalogue: catalogue.is_some(),
        advisories,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_entries_newer_than_the_installed_one_count() {
        let log = "glibc (2.39-3) noble-security; urgency=medium\n\n  * CVE-2026-1111 and CVE-2026-22222, CVE-12-1\n\n -- A <a@b>  date\n\nglibc (2.39-2) noble-security; urgency=high\n\n  - debian/patches/CVE-2025-3333.patch\n\nglibc (2.39-1) noble; urgency=low\n\n  * CVE-2020-4444\n";
        assert_eq!(entries(log).len(), 3);
        let (cves, urgency) = since(log, "2.39-1", &|v, old| v > old);
        assert_eq!(
            cves.into_iter().collect::<Vec<_>>(),
            ["CVE-2025-3333", "CVE-2026-1111", "CVE-2026-22222"]
        );
        assert_eq!(urgency, "high");
        assert!(cve_ids("CVE-2026-").is_empty() && cve_ids("CVE-2026-12").is_empty());
    }

    #[test]
    fn packages_group_by_source_and_the_exploited_come_first() {
        let p = |name: &str, security| Package {
            name: name.into(),
            old: "1".into(),
            new: "2".into(),
            security,
        };
        let sources = BTreeMap::from([
            ("libc6".to_owned(), "glibc".to_owned()),
            ("libc-bin".to_owned(), "glibc".to_owned()),
        ]);
        let mut list = group(
            &[
                p("libc6", true),
                p("libc-bin", true),
                p("curl", true),
                p("mc", false),
            ],
            &sources,
        );
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].packages, ["libc6", "libc-bin"]);
        list[1].cves = vec!["CVE-2026-1111".into(), "CVE-2026-2222".into()];
        list[0].cves = vec!["CVE-2026-3333".into()];
        list[0].exploited = list[0].cves.clone();
        order(&mut list);
        assert_eq!(list[0].source, "curl");
        let ids = catalogue_ids(r#"{"vulnerabilities":[{"cveID":"CVE-2026-3333"}]}"#).unwrap();
        assert!(ids.contains("CVE-2026-3333"));
        assert!(catalogue_ids("<html>").is_none());
    }

    #[test]
    fn one_output_is_cut_by_the_names_asked_for() {
        let text = "glibc (2) a; urgency=low\n  x\neglibc (1) a; urgency=low\n  y\ncurl (8) a; urgency=high\n  z\n";
        let parts = split(text, &BTreeSet::from(["glibc", "curl", "jq"]));
        assert_eq!(parts.len(), 2);
        assert!(parts["glibc"].contains("eglibc") && !parts["glibc"].contains("curl"));
    }
}
