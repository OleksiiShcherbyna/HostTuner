//! Chart data and text analysis for before/after results. Rendering lives in `chart_view`.
use super::{Measurement, ToolSample, comparison_issues, metric_verdicts};

#[derive(Debug, Clone, PartialEq)]
pub struct ChartRow {
    pub name: String,
    pub unit: String,
    pub lower_is_better: bool,
    pub before_median: f64,
    pub after_median: Option<f64>,
    pub before_runs: Vec<f64>,
    pub after_runs: Vec<f64>,
    pub delta_pct: Option<f64>,
    pub verdict: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct ChartData {
    pub rows: Vec<ChartRow>,
    pub issues: Vec<String>,
    pub has_after: bool,
}

fn tool_runs(tool: &ToolSample, latency: Option<u8>) -> Vec<f64> {
    tool.runs
        .iter()
        .filter_map(|r| match latency {
            Some(95) => r.p95_us,
            Some(_) => r.p99_us,
            None => Some(r.value),
        })
        .collect()
}

fn delta(old: f64, new: f64) -> Option<f64> {
    (old > 0.0).then(|| (new - old) / old * 100.0)
}

/// Rows for a baseline-only view (no "after" values yet).
pub fn baseline_data(before: &Measurement) -> ChartData {
    let mut data = ChartData::default();
    let cpu: Vec<f64> = before.cpu_runs.iter().map(|v| *v as f64).collect();
    data.rows.push(ChartRow {
        name: "CPU".into(),
        unit: "operations/s".into(),
        lower_is_better: false,
        before_median: before.operations_per_second as f64,
        after_median: None,
        before_runs: cpu,
        after_runs: Vec::new(),
        delta_pct: None,
        verdict: "baseline",
    });
    for tool in &before.tools {
        if let Some(stats) = &tool.stats {
            data.rows.push(ChartRow {
                name: tool.tool.clone(),
                unit: stats.unit.clone(),
                lower_is_better: super::lower_is_better(&tool.tool),
                before_median: stats.median,
                after_median: None,
                before_runs: tool_runs(tool, None),
                after_runs: Vec::new(),
                delta_pct: None,
                verdict: "baseline",
            });
        }
    }
    data
}

pub fn chart_data(before: &Measurement, after: &Measurement) -> ChartData {
    let issues = comparison_issues(before, after);
    let verdicts = metric_verdicts(before, after, issues.is_empty());
    let verdict = |name: &str| verdicts.get(name).copied().unwrap_or("unconfirmed");
    let mut data = ChartData {
        rows: Vec::new(),
        issues,
        has_after: true,
    };
    let (b_cpu, a_cpu): (Vec<f64>, Vec<f64>) = (
        before.cpu_runs.iter().map(|v| *v as f64).collect(),
        after.cpu_runs.iter().map(|v| *v as f64).collect(),
    );
    let (old, new) = (
        before.operations_per_second as f64,
        after.operations_per_second as f64,
    );
    data.rows.push(ChartRow {
        name: "CPU".into(),
        unit: "operations/s".into(),
        lower_is_better: false,
        before_median: old,
        after_median: Some(new),
        before_runs: b_cpu,
        after_runs: a_cpu,
        delta_pct: delta(old, new),
        verdict: verdict("CPU"),
    });
    for current in &after.tools {
        let prior = before
            .tools
            .iter()
            .find(|t| t.tool == current.tool && t.target == current.target);
        let (Some(prior), Some(new_stats)) = (prior, current.stats.as_ref()) else {
            continue;
        };
        let Some(old_stats) = prior.stats.as_ref() else {
            continue;
        };
        let lower = super::lower_is_better(&current.tool);
        data.rows.push(ChartRow {
            name: current.tool.clone(),
            unit: new_stats.unit.clone(),
            lower_is_better: lower,
            before_median: old_stats.median,
            after_median: Some(new_stats.median),
            before_runs: tool_runs(prior, None),
            after_runs: tool_runs(current, None),
            delta_pct: delta(old_stats.median, new_stats.median),
            verdict: verdict(&current.tool),
        });
        for (label, pick) in [("p95", 95u8), ("p99", 99u8)] {
            let (o, n) = if pick == 95 {
                (old_stats.median_p95_us, new_stats.median_p95_us)
            } else {
                (old_stats.median_p99_us, new_stats.median_p99_us)
            };
            if let (Some(o), Some(n)) = (o, n) {
                let name = format!("{} {label}", current.tool);
                data.rows.push(ChartRow {
                    unit: "µs".into(),
                    lower_is_better: true,
                    before_median: o,
                    after_median: Some(n),
                    before_runs: tool_runs(prior, Some(pick)),
                    after_runs: tool_runs(current, Some(pick)),
                    delta_pct: delta(o, n),
                    verdict: verdict(&name),
                    name,
                });
            }
        }
    }
    data
}

fn count(rows: &[ChartRow], verdict: &str) -> usize {
    rows.iter().filter(|r| r.verdict == verdict).count()
}

fn setting_changes(before: &Measurement, after: &Measurement) -> Vec<String> {
    let mut out = Vec::new();
    if before.settings.swappiness != after.settings.swappiness {
        out.push(format!(
            "vm.swappiness {} -> {}",
            before.settings.swappiness.as_deref().unwrap_or("?"),
            after.settings.swappiness.as_deref().unwrap_or("?")
        ));
    }
    for (cpu, old) in &before.settings.cpu_governors {
        if after
            .settings
            .cpu_governors
            .get(cpu)
            .is_some_and(|n| n != old)
        {
            out.push(format!(
                "{cpu} governor {old} -> {}",
                after.settings.cpu_governors[cpu]
            ));
        }
    }
    for (dev, old) in &before.settings.io_schedulers {
        if after
            .settings
            .io_schedulers
            .get(dev)
            .is_some_and(|n| n != old)
        {
            out.push(format!(
                "{dev} I/O scheduler {old} -> {}",
                after.settings.io_schedulers[dev]
            ));
        }
    }
    out
}

/// Plain-English analysis shown under the charts.
pub fn analysis(
    before: &Measurement,
    after: Option<&Measurement>,
    data: &ChartData,
    virtualized: bool,
) -> String {
    let mut out = String::from("SERVER OPTIMIZATION ANALYSIS\n\n");
    let Some(after) = after else {
        out.push_str(&format!(
            "Baseline saved: {} metrics, five runs each. The bars show the median and the small chart beside each bar shows the spread of the five runs.\nNext: review the plan, give consent, apply, then measure again to see before/after charts.\n",
            data.rows.len()
        ));
        if virtualized {
            out.push_str(VM_CAVEAT);
        }
        return out;
    };
    let (better, worse, same, unconfirmed) = (
        count(&data.rows, "better"),
        count(&data.rows, "worse"),
        count(&data.rows, "no difference"),
        count(&data.rows, "unconfirmed"),
    );
    out.push_str(&format!(
        "Result: {better} better, {worse} worse, {same} no difference, {unconfirmed} unconfirmed.\n"
    ));
    let changes = setting_changes(before, after);
    if changes.is_empty() {
        out.push_str("Settings that changed between the two measurements: none detected.\n");
    } else {
        out.push_str(&format!(
            "Settings that changed between the two measurements: {}.\n",
            changes.join("; ")
        ));
    }
    let scored: Vec<&ChartRow> = data
        .rows
        .iter()
        .filter(|r| r.delta_pct.is_some() && matches!(r.verdict, "better" | "worse"))
        .collect();
    let gain = |r: &&ChartRow| {
        let d = r.delta_pct.unwrap_or(0.0);
        if r.lower_is_better { -d } else { d }
    };
    if let Some(best) = scored.iter().max_by(|a, b| gain(a).total_cmp(&gain(b)))
        && gain(best) > 0.0
    {
        out.push_str(&format!(
            "Biggest improvement: {} ({:+.1}%).\n",
            best.name,
            best.delta_pct.unwrap_or(0.0)
        ));
    }
    if let Some(worst) = scored.iter().min_by(|a, b| gain(a).total_cmp(&gain(b)))
        && gain(worst) < 0.0
    {
        out.push_str(&format!(
            "Biggest regression: {} ({:+.1}%).\n",
            worst.name,
            worst.delta_pct.unwrap_or(0.0)
        ));
    }
    out.push_str("A change of 3% or less counts as no difference. This is a simple rule, not a statistical test.\n");
    if !data.issues.is_empty() {
        out.push_str("\nWhy the result is not confirmed:\n");
        for issue in &data.issues {
            out.push_str(&format!("  - {issue}\n"));
        }
    }
    out.push_str("\nRecommendation: ");
    out.push_str(&if !data.issues.is_empty() || unconfirmed > 0 {
        "RESULT NOT CONFIRMED. Fix the errors and measure again, or roll back (press r). Do not treat this change as successful.".to_string()
    } else if worse > 0 {
        "Roll back (press r): at least one metric got worse.".to_string()
    } else if better > 0 {
        "Keep (press k): nothing got worse and at least one metric improved. You can still roll back at any time.".to_string()
    } else {
        "No measurable difference. Keeping is harmless; rolling back (press r) returns you to the defaults.".to_string()
    });
    out.push('\n');
    if virtualized {
        out.push_str(VM_CAVEAT);
    }
    out
}

const VM_CAVEAT: &str = "\nNot verified: this server is virtual. CPU governor behaviour, interrupt (IRQ) handling and real storage or network latency can only be verified on physical hardware.\n";

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(ops: u64) -> Measurement {
        Measurement {
            kernel_trial: false,
            created_unix: 1,
            baseline_id: "b".into(),
            cpu_runs: vec![ops; 5],
            architecture: "x86_64".into(),
            kernel: Some("k".into()),
            cpu_model: Some("c".into()),
            elapsed_micros: 1,
            operations: ops,
            operations_per_second: ops,
            network: super::super::NetworkSample {
                listen_overflows_delta: None,
                passive_opens_delta: None,
                listeners: vec![],
            },
            settings: Default::default(),
            tools: vec![],
        }
    }

    #[test]
    fn cpu_gain_is_better_and_recommends_keep() {
        let (a, b) = (sample(1000), sample(1200));
        let data = chart_data(&a, &b);
        assert_eq!(data.rows[0].verdict, "better");
        assert!((data.rows[0].delta_pct.unwrap() - 20.0).abs() < 1e-9);
        let text = analysis(&a, Some(&b), &data, false);
        assert!(text.contains("1 better, 0 worse"));
        assert!(text.contains("Keep (press k)"));
        assert!(!text.contains("Not verified"));
    }

    #[test]
    fn regression_recommends_rollback_and_vm_caveat_is_shown() {
        let (a, b) = (sample(1000), sample(800));
        let data = chart_data(&a, &b);
        let text = analysis(&a, Some(&b), &data, true);
        assert!(text.contains("Roll back (press r)"));
        assert!(text.contains("Biggest regression: CPU"));
        assert!(text.contains("Not verified: this server is virtual"));
    }

    #[test]
    fn mismatched_baseline_is_unconfirmed_never_a_success() {
        let a = sample(1000);
        let mut b = sample(1200);
        b.baseline_id = "other".into();
        let data = chart_data(&a, &b);
        assert!(!data.issues.is_empty());
        assert_eq!(data.rows[0].verdict, "unconfirmed");
        let text = analysis(&a, Some(&b), &data, false);
        assert!(text.contains("RESULT NOT CONFIRMED"));
        assert!(!text.contains("Keep (press k)"));
    }

    #[test]
    fn baseline_view_has_no_after_values() {
        let a = sample(1000);
        let data = baseline_data(&a);
        assert!(data.rows[0].after_median.is_none());
        assert!(analysis(&a, None, &data, false).contains("Baseline saved"));
    }
}
