//! One Markdown or HTML file with everything Tunewright knows about the host: the review for a person to read or keep.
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
    /// Bottleneck diagnosis over a short window.
    pub diagnosis: Option<&'a crate::diagnose::Diagnosis>,
    pub compliance: Option<&'a crate::compliance::Report>,
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

/// Gathers everything the full report needs. Read-only; the diagnosis samples for 5 seconds.
pub fn collect(root: &std::path::Path, profile: &str) -> anyhow::Result<String> {
    let host = crate::scan_host();
    let p = crate::profiles::load(
        profile,
        &[std::path::PathBuf::from("/etc/tunewright/profiles")],
    )?;
    let plan = crate::build_plan(&p, &host);
    let facts = audit::gather(root);
    let items = audit::audit(&host, &facts);
    let lat = lowlat::gather(root, host.virtualization.is_some(), &lowlat::system_runner);
    let findings = lowlat::findings(&lat, None);
    let diagnosis = crate::diagnose::run(root, 5, None)?;
    let comparison = crate::bench::load_pair(root)
        .ok()
        .map(|(b, a)| crate::bench::export_markdown(&b, &a));
    let compliance = crate::compliance::run(root);
    Ok(render(&Parts {
        host: &host,
        audit: &items,
        latency: &lat,
        findings: &findings,
        profile_title: &p.title,
        plan: &plan,
        comparison,
        diagnosis: Some(&diagnosis),
        compliance: Some(&compliance),
    }))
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
    if let Some(d) = p.diagnosis {
        m.push_str(&format!("\n## Bottleneck ({:.0} s window)\n\n", d.seconds));
        if d.findings.is_empty() {
            m.push_str("Nothing crossed a threshold. Repeat while the server is slow.\n");
        }
        for f in &d.findings {
            m.push_str(&format!(
                "- **{} — {}:** {}\n",
                f.level.label(),
                f.area,
                f.text
            ));
            m.push_str(&format!("  - Next: {}\n", f.next.replace('`', "'")));
        }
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
    if let Some(c) = p.compliance {
        m.push_str(&crate::compliance::markdown(c));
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

/// Escapes text and turns the two inline marks `render` uses (code and bold) into tags.
fn inline(text: &str) -> String {
    let safe = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut out = String::new();
    // Odd pieces are inside backticks; bold is not applied there.
    for (i, piece) in safe.split('`').enumerate() {
        if i % 2 == 1 {
            out.push_str(&format!("<code>{piece}</code>"));
            continue;
        }
        for (j, part) in piece.split("**").enumerate() {
            if j % 2 == 1 {
                out.push_str(&format!("<strong>{part}</strong>"));
            } else {
                out.push_str(part);
            }
        }
    }
    out
}

/// Splits a table row on unescaped pipes.
fn cells(row: &str) -> Vec<String> {
    let row = row.trim().trim_start_matches('|');
    let row = row.strip_suffix('|').unwrap_or(row);
    row.replace("\\|", "\u{0}")
        .split('|')
        .map(|c| c.trim().replace('\u{0}', "|"))
        .collect()
}

fn close(html: &mut String, open: &mut &'static str, next: &'static str) {
    if *open != next {
        if !open.is_empty() {
            html.push_str(&format!("</{open}>\n"));
        }
        if !next.is_empty() {
            html.push_str(&format!("<{next}>\n"));
        }
        *open = next;
    }
}

/// A self-contained HTML page from the Markdown of `render`. Host data is escaped.
pub fn to_html(markdown: &str) -> String {
    let mut html = String::from(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>Tunewright report</title>\n<style>\n\
         body{font:15px/1.5 system-ui,sans-serif;max-width:62rem;margin:2rem auto;padding:0 1rem}\n\
         table{border-collapse:collapse;display:block;overflow-x:auto}\n\
         th,td{border:1px solid #bbb;padding:.3rem .6rem;text-align:left;vertical-align:top}\n\
         code{background:#8882;padding:0 .2rem}\n\
         </style>\n</head>\n<body>\n",
    );
    let mut open = "";
    let mut header_row = false;
    for line in markdown.lines() {
        let text = line.trim_start();
        if text.starts_with('|') {
            if open != "table" {
                close(&mut html, &mut open, "table");
                header_row = true;
            }
            let row = cells(text);
            let rule = |c: &String| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':');
            if row.iter().all(rule) {
                continue;
            }
            // The server table has an empty header; leave it out.
            if !(header_row && row.iter().all(String::is_empty)) {
                let tag = if header_row { "th" } else { "td" };
                html.push_str("<tr>");
                for c in &row {
                    html.push_str(&format!("<{tag}>{}</{tag}>", inline(c)));
                }
                html.push_str("</tr>\n");
            }
            header_row = false;
        } else if let Some(item) = text.strip_prefix("- ") {
            close(&mut html, &mut open, "ul");
            html.push_str(&format!("<li>{}</li>\n", inline(item)));
        } else if let Some(quote) = text.strip_prefix("> ") {
            close(&mut html, &mut open, "blockquote");
            html.push_str(&format!("<p>{}</p>\n", inline(quote)));
        } else {
            close(&mut html, &mut open, "");
            let level = text.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&level) && text[level..].starts_with(' ') {
                let title = inline(text[level..].trim());
                html.push_str(&format!("<h{level}>{title}</h{level}>\n"));
            } else if !text.is_empty() {
                html.push_str(&format!("<p>{}</p>\n", inline(text)));
            }
        }
    }
    close(&mut html, &mut open, "");
    html.push_str("</body>\n</html>\n");
    html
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
            id: "",
            values: Vec::new(),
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
            diagnosis: None,
            compliance: None,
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

    #[test]
    fn html_has_tables_and_lists_and_escapes_host_data() {
        let md = "# T\n\n| | |\n|---|---|\n| CPU | <script> a \\| b |\n\n- **Info — net:** x & y\n  - By hand: `a<b **c**`\n\n> note\n";
        let html = to_html(md);
        for part in [
            "<h1>T</h1>",
            "<td>&lt;script&gt; a | b</td>",
            "<li><strong>Info — net:</strong> x &amp; y</li>",
            "<li>By hand: <code>a&lt;b **c**</code></li>",
            "<blockquote>\n<p>note</p>\n</blockquote>",
            "</html>",
        ] {
            assert!(html.contains(part), "{part} in {html}");
        }
        assert!(!html.contains("<script>") && !html.contains("<th></th>"));
    }
}
