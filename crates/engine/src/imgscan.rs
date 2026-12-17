//! Vulnerabilities of container images: which images run, and a scan of one with Trivy, run as
//! a container itself so that nothing is installed on the server. Reading only; the scanner image
//! is pulled the first time and its database stays in a volume.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::process::Command;

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Finding {
    pub id: String,
    pub package: String,
    pub installed: String,
    pub fixed: String,
    pub severity: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Report {
    pub image: String,
    pub critical: usize,
    pub high: usize,
    /// How many of those have a fixed version out.
    pub fixable: usize,
    /// The worst first, at most thirty.
    pub top: Vec<Finding>,
}

/// Images of the containers that exist, each once.
pub fn images() -> Result<Vec<String>> {
    let o = Command::new("docker")
        .args(["ps", "-a", "--format", "{{.Image}}"])
        .output()
        .context("docker is not available")?;
    ensure!(o.status.success(), "docker ps failed");
    let mut list: Vec<String> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    list.sort();
    list.dedup();
    Ok(list)
}

/// An image reference as docker prints it: letters, digits and `/ : . _ - @`.
pub fn valid_image(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/:._-@".contains(c))
}

/// Trivy's JSON, boiled down.
pub fn parse(image: &str, json: &str) -> Result<Report> {
    let v: Value = serde_json::from_str(json).context("the scanner did not answer in JSON")?;
    let mut all = Vec::new();
    for result in v["Results"].as_array().into_iter().flatten() {
        for f in result["Vulnerabilities"].as_array().into_iter().flatten() {
            let text = |k: &str| f[k].as_str().unwrap_or_default().to_owned();
            all.push(Finding {
                id: text("VulnerabilityID"),
                package: text("PkgName"),
                installed: text("InstalledVersion"),
                fixed: text("FixedVersion"),
                severity: text("Severity"),
                title: text("Title"),
            });
        }
    }
    let rank = |s: &str| if s == "CRITICAL" { 0 } else { 1 };
    all.sort_by(|a, b| {
        rank(&a.severity)
            .cmp(&rank(&b.severity))
            .then(b.fixed.is_empty().cmp(&a.fixed.is_empty()).reverse())
            .then(a.id.cmp(&b.id))
    });
    Ok(Report {
        image: image.to_owned(),
        critical: all.iter().filter(|f| f.severity == "CRITICAL").count(),
        high: all.iter().filter(|f| f.severity == "HIGH").count(),
        fixable: all.iter().filter(|f| !f.fixed.is_empty()).count(),
        top: all.into_iter().take(30).collect(),
    })
}

pub fn scan(image: &str) -> Result<Report> {
    crate::tui::ensure_root()?;
    ensure!(valid_image(image), "That is not an image name");
    let o = Command::new("docker")
        .args([
            "run",
            "--rm",
            "-v",
            "/var/run/docker.sock:/var/run/docker.sock",
            "-v",
            "hosttuner-trivy:/root/.cache",
            "aquasec/trivy:latest",
            "image",
            "--quiet",
            "--format",
            "json",
            "--severity",
            "HIGH,CRITICAL",
            image,
        ])
        .output()
        .context("docker is not available")?;
    ensure!(
        o.status.success(),
        "the scan failed: {}",
        String::from_utf8_lossy(&o.stderr)
            .lines()
            .last()
            .unwrap_or_default()
    );
    parse(image, &String::from_utf8_lossy(&o.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_is_counted_and_sorted() {
        let json = r#"{"Results":[{"Vulnerabilities":[
            {"VulnerabilityID":"CVE-2","PkgName":"b","InstalledVersion":"1","FixedVersion":"","Severity":"HIGH","Title":"t2"},
            {"VulnerabilityID":"CVE-1","PkgName":"a","InstalledVersion":"1","FixedVersion":"2","Severity":"CRITICAL","Title":"t1"},
            {"VulnerabilityID":"CVE-3","PkgName":"c","InstalledVersion":"1","FixedVersion":"3","Severity":"HIGH","Title":"t3"}]},
            {"Vulnerabilities":null}]}"#;
        let r = parse("nginx:1", json).unwrap();
        assert_eq!((r.critical, r.high, r.fixable), (1, 2, 2));
        assert_eq!(r.top[0].id, "CVE-1");
        assert!(parse("x", "nonsense").is_err());
    }

    #[test]
    fn a_real_trivy_report_is_read() {
        let r = parse("postgres:16-alpine", include_str!("imgscan_real.json")).unwrap();
        assert!(r.critical + r.high > 0 && !r.top.is_empty());
        assert!(
            r.top
                .iter()
                .all(|f| f.id.starts_with("CVE-") && !f.package.is_empty())
        );
    }

    #[test]
    fn names_are_checked() {
        assert!(valid_image("ghcr.io/a/b:1.2@sha256:ab"));
        assert!(!valid_image("-v /:/x"));
        assert!(!valid_image("a b"));
    }
}
