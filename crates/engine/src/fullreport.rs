//! One Markdown file with everything Tunewright knows about the host: the review for a person to read or keep.
use crate::{HostScan, Recommendation, audit, lowlat};

pub struct Parts<'a> {
    pub host: &'a HostScan,
    pub audit: &'a [audit::AuditItem],
    pub latency: &'a lowlat::Latency,
    pub findings: &'a [lowlat::Finding],
    pub profile_title: &'a str,
    pub plan: &'a [Recommendation],
    /// Markdown of the before/after comparison, when both measurements exist.
    pub comparison: Option<String>,
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

pub fn render(p: &Parts) -> String {
    let h = p.host;
    let mut m = String::from("# Tunewright report\n\n");
    m.push_str(
        "This report was written by a read-only run. Nothing was changed to produce it.\n\n",
    );
    m.push_str("## This server\n\n| | |\n|---|---|\n");
    let rows = [
        ("System", h.os.clone().unwrap_or_else(|| "unknown".into())),
        (
            "Kernel",
            format!(
                "{} ({})",
                h.kernel.clone().unwrap_or_default(),
                h.architecture
            ),
        ),
        (
            "CPU",
            format!(
                "{} × {}",
                h.cpu_count.unwrap_or(0),
                h.cpu_model.clone().unwrap_or_default()
            ),
        ),
        (
            "Memory",
            h.memory_total_kib
                .map(|k| format!("{:.1} GiB", k as f64 / 1024.0 / 1024.0))
                .unwrap_or_default(),
        ),
        (
            "Type",
            h.virtualization
                .clone()
                .map(|v| format!("virtual machine ({v})"))
                .unwrap_or_else(|| "bare metal".into()),
        ),
        (
            "Supported platform",
            if h.supported_platform {
                "yes".into()
            } else {
                "no — nothing would be changed".into()
            },
        ),
    ];
    for (k, v) in rows {
        m.push_str(&format!("| {k} | {} |\n", cell(&v)));
    }
    m.push_str("\n## Security audit\n\n");
    let shown: Vec<_> = p
        .audit
        .iter()
        .filter(|i| i.severity >= audit::Severity::Warn)
        .collect();
    if shown.is_empty() {
        m.push_str("Nothing notable found.\n");
    } else {
        m.push_str("| Level | Area | Finding | Fix |\n|---|---|---|---|\n");
        for i in shown {
            let level = if i.severity == audit::Severity::Problem {
                "Problem"
            } else {
                "Warning"
            };
            let fix = i
                .fix
                .map(|f| format!("`tw fix preview {f}`"))
                .unwrap_or_default();
            m.push_str(&format!(
                "| {level} | {} | {} | {fix} |\n",
                i.area,
                cell(&i.text)
            ));
        }
    }
    m.push_str(&format!("\n## Plan: {}\n\n", p.profile_title));
    if p.plan.is_empty() {
        m.push_str("No changes are recommended.\n");
    } else {
        m.push_str("| Setting | Now | Proposed | Why | Risk |\n|---|---|---|---|---|\n");
        for r in p.plan {
            m.push_str(&format!(
                "| `{}` | {} | {} | {} | {} |\n",
                r.key,
                cell(&r.current),
                cell(&r.proposed),
                cell(&r.summary),
                cell(&r.risk)
            ));
        }
        m.push_str("\nEvery change is saved in a journal and can be undone with `tw rollback`.\n");
    }
    m.push_str("\n## Latency review\n\n");
    m.push_str(&format!(
        "CPUs: {}, NUMA nodes: {}, clock source: {}.\n\n",
        p.latency.cpu_count,
        p.latency.numa.len().max(1),
        p.latency.clocksource.as_deref().unwrap_or("unknown")
    ));
    if p.findings.is_empty() {
        m.push_str("Nothing to report.\n");
    }
    for level in [
        lowlat::Level::Warn,
        lowlat::Level::Candidate,
        lowlat::Level::Info,
    ] {
        for f in p.findings.iter().filter(|f| f.level == level) {
            let tag = match level {
                lowlat::Level::Warn => "Warning",
                lowlat::Level::Candidate => "Candidate",
                lowlat::Level::Info => "Info",
            };
            m.push_str(&format!("- **{tag} — {}:** {}\n", f.area, f.text));
            if !f.how.is_empty() {
                m.push_str(&format!("  - By hand: `{}`\n", f.how.replace('`', "'")));
            }
        }
    }
    m.push_str("\nA candidate is something worth testing, not a promise.\n");
    m.push_str("\n## Measurements\n\n");
    match &p.comparison {
        Some(text) => m.push_str(text),
        None => m.push_str("No before/after measurement is saved yet. Run `sudo tw bench`, apply, then `sudo tw bench --after`.\n"),
    }
    if h.virtualization.is_some() {
        m.push_str("\n> This host is a virtual machine. Results here do not prove the same speed-ups on real hardware.\n");
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_has_every_section_and_escapes_tables() {
        let host = HostScan {
            supported_platform: true,
            os: Some("Ubuntu 24.04".into()),
            ..Default::default()
        };
        let items = vec![audit::AuditItem {
            area: "ssh",
            severity: audit::Severity::Problem,
            text: "a | b".into(),
            fix: Some("ssh-root-login-off"),
        }];
        let latency = lowlat::Latency::default();
        let parts = Parts {
            host: &host,
            audit: &items,
            latency: &latency,
            findings: &[],
            profile_title: "Web",
            plan: &[],
            comparison: None,
        };
        let text = render(&parts);
        for part in [
            "# Tunewright report",
            "## This server",
            "## Security audit",
            "## Plan: Web",
            "## Latency review",
            "## Measurements",
        ] {
            assert!(text.contains(part), "{part}");
        }
        assert!(text.contains("a \\| b") && text.contains("`tw fix preview ssh-root-login-off`"));
        assert!(text.contains("No before/after measurement"));
    }
}
