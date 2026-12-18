//! Explicitly approved, bounded benchmark series and paired reports.
mod charts;
mod series;
use crate::{HostScan, scan::ListenerQueue};
pub use charts::{ChartData, ChartRow, analysis, baseline_data, chart_data};
use serde::{Deserialize, Serialize};
pub use series::{Options, Reading, Stats};
use std::os::unix::process::CommandExt;
use std::{
    collections::BTreeMap,
    fs,
    hint::black_box,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Better,
    Worse,
    Neutral,
    Inconclusive,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Measurement {
    pub created_unix: u64,
    #[serde(default)]
    pub baseline_id: String,
    #[serde(default)]
    pub cpu_runs: Vec<u64>,
    pub architecture: String,
    pub kernel: Option<String>,
    pub cpu_model: Option<String>,
    pub elapsed_micros: u128,
    pub operations: u64,
    pub operations_per_second: u64,
    pub network: NetworkSample,
    #[serde(default)]
    pub settings: SettingsSnapshot,
    #[serde(default)]
    pub tools: Vec<ToolSample>,
    /// Set on the "after" run of a kernel trial: a different kernel is expected there.
    #[serde(default)]
    pub kernel_trial: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SettingsSnapshot {
    pub swappiness: Option<String>,
    pub hugepages: Option<String>,
    pub cpu_governors: BTreeMap<String, String>,
    pub io_schedulers: BTreeMap<String, String>,
    pub irq_total: u64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSample {
    pub target: String,
    pub runs: Vec<Reading>,
    pub errors: Vec<String>,
    pub stats: Option<Stats>,
    pub tool: String,
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkSample {
    pub listen_overflows_delta: Option<u64>,
    pub passive_opens_delta: Option<u64>,
    pub listeners: Vec<ListenerQueue>,
}

pub fn measure(scan: &HostScan) -> Measurement {
    let start = Instant::now();
    let mut scores = Vec::with_capacity(series::RUNS);
    let mut operations = 0u64;
    for round in 0..series::RUNS as u64 {
        let round_start = Instant::now();
        let until = round_start + Duration::from_millis(250);
        let mut x = 0x9e3779b97f4a7c15u64 ^ round;
        let mut round_ops = 0u64;
        while Instant::now() < until {
            for _ in 0..20_000 {
                x = black_box(
                    x.wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407),
                );
            }
            round_ops += 20_000;
        }
        black_box(x);
        let micros = round_start.elapsed().as_micros().max(1);
        scores.push((round_ops as u128 * 1_000_000 / micros) as u64);
        operations += round_ops;
    }
    let elapsed = start.elapsed();
    let mut sorted = scores.clone();
    sorted.sort_unstable();
    Measurement {
        kernel_trial: false,
        created_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        architecture: scan.architecture.clone(),
        kernel: scan.kernel.clone(),
        cpu_model: scan.cpu_model.clone(),
        elapsed_micros: elapsed.as_micros(),
        operations,
        operations_per_second: sorted[series::RUNS / 2],
        cpu_runs: scores,
        baseline_id: format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            std::process::id()
        ),
        network: NetworkSample {
            listen_overflows_delta: scan.listen_overflow_delta,
            passive_opens_delta: scan.passive_opens_delta,
            listeners: scan.listener_queues.clone(),
        },
        settings: SettingsSnapshot {
            swappiness: scan.sysctls.get("vm.swappiness").cloned(),
            hugepages: scan.sysctls.get("vm.nr_hugepages").cloned(),
            cpu_governors: scan.cpu_governors.clone(),
            io_schedulers: scan.io_schedulers.clone(),
            irq_total: scan.irq_counts.values().copied().sum(),
        },
        tools: Vec::new(),
    }
}

fn safe_peer(peer: &str) -> bool {
    !peer.is_empty()
        && peer.len() <= 253
        && peer
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'_'))
}

fn find_executable(name: &str) -> Option<std::path::PathBuf> {
    ["/usr/bin", "/usr/sbin", "/bin", "/sbin"]
        .iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

fn run_bounded(
    path: &Path,
    args: &[&str],
    limit_secs: u64,
) -> std::io::Result<(std::process::ExitStatus, std::process::Output)> {
    let mut command = Command::new(path);
    command
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .env("HOME", "/nonexistent")
        .process_group(0);
    if path.ends_with("pgbench") {
        command.env("PGOPTIONS", "-c default_transaction_read_only=on");
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Drain both pipes while the benchmark runs. Either pipe can block the child.
    fn drain(
        mut pipe: impl std::io::Read + Send + 'static,
    ) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes)?;
            Ok(bytes)
        })
    }
    let deadline = Instant::now() + Duration::from_secs(limit_secs);
    let stdout = drain(child.stdout.take().expect("piped stdout"));
    let stderr = drain(child.stderr.take().expect("piped stderr"));
    loop {
        if let Some(status) = child
            .try_wait()?
            .filter(|_| stdout.is_finished() && stderr.is_finished())
        {
            let stdout = stdout
                .join()
                .map_err(|_| std::io::Error::other("stdout reader failed"))??;
            let stderr = stderr
                .join()
                .map_err(|_| std::io::Error::other("stderr reader failed"))??;
            return Ok((
                status,
                std::process::Output {
                    status,
                    stdout,
                    stderr,
                },
            ));
        }
        if Instant::now() >= deadline {
            // Stop descendants too (fio workers, for example).
            // SAFETY: `kill` only sends a signal; a negative id targets the child's own process group,
            // and a stale id merely makes the call fail, which is ignored.
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "time limit exceeded",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn store_baseline(root: &Path, measurement: &Measurement) -> anyhow::Result<()> {
    store(root, "baseline.json", measurement)
}
fn store(root: &Path, name: &str, measurement: &Measurement) -> anyhow::Result<()> {
    let dir = root.join("var/lib/hosttuner/benchmarks");
    fs::create_dir_all(&dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    temp.write_all(&serde_json::to_vec_pretty(measurement)?)?;
    temp.as_file().sync_all()?;
    temp.persist(dir.join(name))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn run_approved(root: &Path, options: &Options, after: bool) -> anyhow::Result<String> {
    run_with(root, options, after, false)
}

/// The "before" run for a kernel trial, taken on the old kernel.
pub fn baseline_for_kernel(root: &Path, options: &Options) -> anyhow::Result<String> {
    run_with(root, options, false, true)
}

/// The "after" run for a kernel trial: the kernel differs from the baseline on purpose.
pub fn run_for_kernel(root: &Path, options: &Options) -> anyhow::Result<String> {
    run_with(root, options, true, true)
}

fn run_with(
    root: &Path,
    options: &Options,
    after: bool,
    kernel_may_differ: bool,
) -> anyhow::Result<String> {
    options.warning()?;
    let host = crate::scan_host();
    let before = if after {
        let b = load_baseline(root)?;
        let same_host = if kernel_may_differ {
            Measurement {
                kernel: host.kernel.clone(),
                ..b.clone()
            }
        } else {
            b.clone()
        };
        anyhow::ensure!(
            matches_host(&same_host, &host) && !b.baseline_id.is_empty(),
            "There is no compatible baseline measurement. Repeat the baseline measurement"
        );
        Some(b)
    } else {
        None
    };
    let mut result = measure(&host);
    result.tools = series::collect(options);
    result.kernel_trial = kernel_may_differ;
    if let Some(before) = before {
        result.baseline_id = before.baseline_id.clone();
        store(root, "after.json", &result)?;
        Ok(render_comparison(&before, &result))
    } else {
        store_baseline(root, &result)?;
        let mut text = format!("Baseline measurement saved. {}\n", cpu_summary(&result));
        for tool in &result.tools {
            text.push_str(&format!("{}: {}\n", tool.tool, tool.result));
        }
        if result.tools.iter().any(benchmark_failed) {
            text.push_str(
                "RESULT NOT CONFIRMED. Fix the errors and repeat the baseline measurement.\n",
            );
        }
        Ok(text)
    }
}
fn cpu_summary(m: &Measurement) -> String {
    format!(
        "CPU: {} runs, median {} operations/s, range {}–{}",
        m.cpu_runs.len(),
        m.operations_per_second,
        m.cpu_runs.iter().min().unwrap_or(&0),
        m.cpu_runs.iter().max().unwrap_or(&0)
    )
}

pub fn load_pair(root: &Path) -> anyhow::Result<(Measurement, Measurement)> {
    let before = load_baseline(root)?;
    let after: Measurement = serde_json::from_slice(&fs::read(
        root.join("var/lib/hosttuner/benchmarks/after.json"),
    )?)?;
    anyhow::ensure!(
        !before.baseline_id.is_empty() && after.baseline_id == before.baseline_id,
        "There is no repeat measurement for this baseline"
    );
    Ok((before, after))
}

pub fn load_baseline(root: &Path) -> anyhow::Result<Measurement> {
    Ok(serde_json::from_slice(&fs::read(
        root.join("var/lib/hosttuner/benchmarks/baseline.json"),
    )?)?)
}

pub fn matches_host(measurement: &Measurement, scan: &HostScan) -> bool {
    measurement.architecture == scan.architecture
        && measurement.kernel == scan.kernel
        && measurement.cpu_model == scan.cpu_model
}

pub fn compare(before: &Measurement, after: &Measurement) -> Comparison {
    if before.architecture != after.architecture
        || (before.kernel != after.kernel && !after.kernel_trial)
        || before.cpu_model != after.cpu_model
    {
        return Comparison::Inconclusive;
    }
    let old = before.operations_per_second as f64;
    if old == 0.0 {
        return Comparison::Inconclusive;
    }
    let change = (after.operations_per_second as f64 - old) / old;
    if change > 0.03 {
        Comparison::Better
    } else if change < -0.03 {
        Comparison::Worse
    } else {
        Comparison::Neutral
    }
}

fn comparison_issues(before: &Measurement, after: &Measurement) -> Vec<String> {
    let mut failed_tools: Vec<_> = [("before", before), ("after", after)]
        .into_iter()
        .flat_map(|(phase, measurement)| {
            measurement
                .tools
                .iter()
                .filter(|tool| benchmark_failed(tool))
                .map(move |tool| format!("{phase}, {}: {}", tool.tool, tool.result))
        })
        .collect();
    if compare(before, after) == Comparison::Inconclusive
        || before.baseline_id != after.baseline_id
        || before.cpu_runs.len() != series::RUNS
        || after.cpu_runs.len() != series::RUNS
    {
        failed_tools.push("Incomparable source data".into());
    }
    for (a, b) in [(before, after), (after, before)] {
        for sample in a.tools.iter().filter(|s| s.stats.is_some()) {
            if !b.tools.iter().any(|other| {
                other.tool == sample.tool && other.target == sample.target && other.stats.is_some()
            }) {
                failed_tools.push(format!(
                    "{} — no paired measurement with the same target",
                    sample.tool
                ));
            }
        }
    }
    failed_tools.sort();
    failed_tools.dedup();
    failed_tools
}

pub fn export_json(before: &Measurement, after: &Measurement) -> serde_json::Value {
    let issues = comparison_issues(before, after);
    let verdicts = metric_verdicts(before, after, issues.is_empty());
    serde_json::json!({"before":before,"after":after,"comparison":render_comparison(before,after),"issues":issues,"verdicts":verdicts})
}

fn metric_verdicts(
    before: &Measurement,
    after: &Measurement,
    confirmed: bool,
) -> BTreeMap<String, &'static str> {
    let mut verdicts = BTreeMap::new();
    let result = |a, b, lower| {
        if confirmed {
            judge(a, b, lower)
        } else {
            "unconfirmed"
        }
    };
    verdicts.insert(
        "CPU".to_owned(),
        result(
            before.operations_per_second as f64,
            after.operations_per_second as f64,
            false,
        ),
    );
    for current in &after.tools {
        let old = before
            .tools
            .iter()
            .find(|t| t.tool == current.tool && t.target == current.target);
        if let (Some(a), Some(b)) = (old.and_then(|t| t.stats.as_ref()), current.stats.as_ref()) {
            verdicts.insert(
                current.tool.clone(),
                if confirmed {
                    judge_tool(&current.tool, a.median, b.median)
                } else {
                    "unconfirmed"
                },
            );
            if let (Some(a95), Some(b95), Some(a99), Some(b99)) = (
                a.median_p95_us,
                b.median_p95_us,
                a.median_p99_us,
                b.median_p99_us,
            ) {
                verdicts.insert(format!("{} p95", current.tool), result(a95, b95, true));
                verdicts.insert(format!("{} p99", current.tool), result(a99, b99, true));
            }
        } else if current.stats.is_some() || benchmark_failed(current) {
            verdicts.insert(current.tool.clone(), "unconfirmed");
        }
    }
    verdicts
}

pub fn export_markdown(before: &Measurement, after: &Measurement) -> String {
    let issues = comparison_issues(before, after);
    let verdicts = metric_verdicts(before, after, issues.is_empty());
    let mut doc = String::from("# HostTuner — measurement results\n\n");
    if !issues.is_empty() {
        doc.push_str("**Result not confirmed.** Check the errors below. To roll back, run `sudo ht rollback latest`.\n\n");
    }
    doc.push_str("## Medians of five runs\n\n| Test | Unit | Before | After | Verdict |\n|---|---|---:|---:|---|\n");
    let mut row = |name: &str, unit: &str, old: f64, new: f64| {
        let result = verdicts.get(name).copied().unwrap_or("unconfirmed");
        doc.push_str(&format!(
            "| {name} | {unit} | {old:.2} | {new:.2} | {result} |\n"
        ));
    };
    row(
        "CPU",
        "operations/s",
        before.operations_per_second as f64,
        after.operations_per_second as f64,
    );
    for t in &after.tools {
        let old = before
            .tools
            .iter()
            .find(|o| o.tool == t.tool && o.target == t.target);
        if let (Some(a), Some(b)) = (old.and_then(|o| o.stats.as_ref()), t.stats.as_ref()) {
            row(&t.tool, &b.unit, a.median, b.median);
            if let (Some(a95), Some(b95), Some(a99), Some(b99)) = (
                a.median_p95_us,
                b.median_p95_us,
                a.median_p99_us,
                b.median_p99_us,
            ) {
                row(&format!("{} p95", t.tool), "µs", a95, b95);
                row(&format!("{} p99", t.tool), "µs", a99, b99);
            }
        }
    }
    doc.push_str("\nFor speed a higher value is better; for latency a lower value is better. A difference of up to 3% inclusive is treated as insignificant. p95 and p99 are the bounds within which 95% and 99% of operations fall in each run. The table shows the medians of these bounds.\n\n## Ranges and limits\n\n");
    for line in render_comparison(before, after).lines() {
        doc.push_str("    ");
        doc.push_str(line);
        doc.push('\n');
    }
    doc
}

pub fn render_comparison(before: &Measurement, after: &Measurement) -> String {
    let percent = if before.operations_per_second == 0 {
        0.0
    } else {
        (after.operations_per_second as f64 / before.operations_per_second as f64 - 1.0) * 100.0
    };
    let failed_tools = comparison_issues(before, after);
    let verdict = if failed_tools.is_empty() {
        match compare(before, after) {
            Comparison::Better => "better",
            Comparison::Worse => "worse",
            Comparison::Neutral => "no difference",
            Comparison::Inconclusive => "not enough comparable data",
        }
    } else {
        "unconfirmed"
    };
    let network = if failed_tools.is_empty() {
        compare_network(&before.network, &after.network)
    } else {
        "unconfirmed"
    };
    let counter = |n: Option<u64>| n.map_or_else(|| "no data".into(), |v| v.to_string());
    let mut output = String::new();
    if !failed_tools.is_empty() {
        output.push_str("RESULT NOT CONFIRMED: there are errors or incomparable measurements. Do not treat the change as successful. Check the cause; to return, run `sudo ht rollback latest`.\n");
        for failure in &failed_tools {
            output.push_str(&format!("Measurement error — {failure}\n"));
        }
    }
    output.push_str(&format!(
        "Synthetic single-thread CPU test: {verdict}{}.\nBefore: {} operations/s; after: {} operations/s.\nEffect on TCP backlog: {network}\nQueue overflows before/after: {}/{}. Incoming connections before/after: {}/{}.\nThe windows are short and do not create a controlled load; if traffic or listeners differ, the conclusion is undetermined. The CPU test does not predict application speedup.\n",
        if failed_tools.is_empty() { format!(" ({percent:+.1}%)") } else { String::new() },
        before.operations_per_second,
        after.operations_per_second,
        counter(before.network.listen_overflows_delta),
        counter(after.network.listen_overflows_delta),
        counter(before.network.passive_opens_delta),
        counter(after.network.passive_opens_delta)
    ));
    for (label, old, new) in [
        (
            "vm.swappiness",
            before.settings.swappiness.as_deref(),
            after.settings.swappiness.as_deref(),
        ),
        (
            "vm.nr_hugepages",
            before.settings.hugepages.as_deref(),
            after.settings.hugepages.as_deref(),
        ),
    ] {
        if old != new {
            output.push_str(&format!(
                "{label}: {} → {}\n",
                old.unwrap_or("unknown"),
                new.unwrap_or("unknown")
            ));
        }
    }
    output.push_str(&format!("CPU governor: {}; I/O scheduler: {}; IRQ total before/after: {}/{}. The values confirm only that parameters/counters changed, not an improvement in latency. The effect on a physical CPU, IRQs and storage is not verified in QEMU.\n", if before.settings.cpu_governors != after.settings.cpu_governors { "changed" } else { "unchanged" }, if before.settings.io_schedulers != after.settings.io_schedulers { "changed" } else { "unchanged" }, before.settings.irq_total, after.settings.irq_total));
    output.push_str(&format!(
        "Before — {}\nAfter — {}\n",
        cpu_summary(before),
        cpu_summary(after)
    ));
    for new in &after.tools {
        let old = before
            .tools
            .iter()
            .find(|item| item.tool == new.tool && item.target == new.target);
        let prior = old.and_then(|o| o.stats.as_ref());
        let old = old
            .map(|item| item.result.as_str())
            .unwrap_or("no paired measurement");
        output.push_str(&format!(
            "{}: before [{}], after [{}]\n",
            new.tool, old, new.result
        ));
        if !new.target.is_empty() {
            output.push_str(&format!("  Target: {}\n", new.target));
        }
        if let (Some(a), Some(b)) = (prior, new.stats.as_ref()) {
            let verdict = if failed_tools.is_empty() {
                judge_tool(&new.tool, a.median, b.median)
            } else {
                "unconfirmed"
            };
            output.push_str(&format!("  Verdict: {verdict}\n"));
            if let (Some(a95), Some(a99), Some(b95), Some(b99)) = (
                a.median_p95_us,
                a.median_p99_us,
                b.median_p95_us,
                b.median_p99_us,
            ) && failed_tools.is_empty()
            {
                output.push_str(&format!(
                    "  Latency p95 — {}, p99 — {}\n",
                    judge(a95, b95, true),
                    judge(a99, b99, true)
                ));
            }
        } else if new.stats.is_some() || benchmark_failed(new) || prior.is_some() {
            output.push_str("  Verdict: unconfirmed\n");
        }
    }
    output
}

/// Tools whose smaller numbers are better (latency and lag).
pub(crate) fn lower_is_better(tool: &str) -> bool {
    matches!(tool, "cyclictest" | "node RPC latency" | "node sync lag")
}

/// Like `judge`, but a sync lag of exactly zero (fully caught up) is a valid baseline.
fn judge_tool(tool: &str, old: f64, new: f64) -> &'static str {
    if tool == "node sync lag" && old == 0.0 {
        return if new <= 0.0 { "no difference" } else { "worse" };
    }
    judge(old, new, lower_is_better(tool))
}

fn judge(old: f64, new: f64, lower: bool) -> &'static str {
    if old <= 0.0 {
        return "unconfirmed";
    }
    let delta = (new - old) / old * if lower { -1.0 } else { 1.0 };
    if delta > 0.03 {
        "better"
    } else if delta < -0.03 {
        "worse"
    } else {
        "no difference"
    }
}
fn benchmark_failed(sample: &ToolSample) -> bool {
    if !sample.errors.is_empty() {
        return true;
    }
    if sample.stats.is_some() {
        return sample.runs.len() != series::RUNS;
    }
    !sample.result.starts_with("not installed") && !sample.result.starts_with("not started")
}

pub fn compare_network(before: &NetworkSample, after: &NetworkSample) -> &'static str {
    let (Some(old_overflows), Some(old_opens), Some(new_overflows), Some(new_opens)) = (
        before.listen_overflows_delta,
        before.passive_opens_delta,
        after.listen_overflows_delta,
        after.passive_opens_delta,
    ) else {
        return "not enough data";
    };
    if old_opens == 0 || new_opens == 0 {
        return "not enough network load for comparison";
    }
    let load_delta = old_opens.abs_diff(new_opens) as f64 / old_opens.max(new_opens) as f64;
    if load_delta > 0.20 {
        return "undetermined: incoming load differed by more than 20%";
    }
    let listener_ids = |listeners: &[ListenerQueue]| {
        let mut ids: Vec<_> = listeners
            .iter()
            .map(|l| {
                format!(
                    "{}:{}:{}",
                    l.address,
                    l.port,
                    l.process.as_deref().unwrap_or("?")
                )
            })
            .collect();
        ids.sort();
        ids
    };
    if listener_ids(&before.listeners) != listener_ids(&after.listeners) {
        return "undetermined: the listener process or port changed";
    }
    let old_rate = old_overflows as f64 / old_opens as f64;
    let new_rate = new_overflows as f64 / new_opens as f64;
    if old_rate > 0.0 && new_rate == 0.0 {
        "no overflows were seen in the repeat window under comparable load"
    } else if old_rate > 0.0 && new_rate < old_rate * 0.9 {
        "fewer overflows per passive open; repeat the measurement several times"
    } else if new_rate > old_rate * 1.1 {
        "worse: the share of overflows grew"
    } else {
        "no noticeable change in the short window"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(score: u64) -> Measurement {
        Measurement {
            kernel_trial: false,
            created_unix: 1,
            baseline_id: "test".into(),
            cpu_runs: vec![score; 5],
            architecture: "x86_64".into(),
            kernel: Some("k".into()),
            cpu_model: Some("cpu".into()),
            elapsed_micros: 1,
            operations: score,
            operations_per_second: score,
            network: NetworkSample {
                listen_overflows_delta: Some(0),
                passive_opens_delta: Some(100),
                listeners: Vec::new(),
            },
            settings: SettingsSnapshot::default(),
            tools: Vec::new(),
        }
    }
    #[test]
    fn compares_only_like_host_and_uses_noise_band() {
        assert_eq!(compare(&sample(100), &sample(104)), Comparison::Better);
        assert_eq!(compare(&sample(100), &sample(99)), Comparison::Neutral);
        let mut other = sample(200);
        other.kernel = Some("new".into());
        assert_eq!(compare(&sample(100), &other), Comparison::Inconclusive);
    }
    #[test]
    fn stores_and_reads_baseline_in_fixture() {
        let root = tempfile::tempdir().unwrap();
        store_baseline(root.path(), &sample(123)).unwrap();
        assert_eq!(
            load_baseline(root.path()).unwrap().operations_per_second,
            123
        );
    }
    #[test]
    fn network_result_requires_similar_inbound_load() {
        let mut old = sample(100).network;
        let mut new = old.clone();
        old.listen_overflows_delta = Some(5);
        new.listen_overflows_delta = Some(0);
        assert!(compare_network(&old, &new).contains("no overflows were seen"));
        new.passive_opens_delta = Some(0);
        assert!(compare_network(&old, &new).contains("not enough"));
        old.passive_opens_delta = Some(100);
        new.passive_opens_delta = Some(500);
        assert!(compare_network(&old, &new).contains("differed"));
    }

    #[test]
    fn explicit_iperf_peer_rejects_shell_syntax() {
        assert!(safe_peer("127.0.0.1"));
        assert!(safe_peer("bench.example.net"));
        assert!(!safe_peer("-c attacker"));
        assert!(!safe_peer("host; touch /tmp/pwned"));
    }

    #[test]
    fn bounded_command_handles_output_larger_than_pipe_capacity() {
        let (_, output) = run_bounded(
            Path::new("/bin/sh"),
            &[
                "-c",
                "head -c 2097152 /dev/zero && head -c 2097152 /dev/zero >&2",
            ],
            2,
        )
        .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), 2097152);
        assert_eq!(output.stderr.len(), 2097152);
    }

    #[test]
    fn iperf_rejects_incomplete_and_interrupted_results() {
        for json in [
            r#"{"error":"interrupt","end":{"sum_received":{"bits_per_second":123}}}"#,
            r#"{"end":{}}"#,
            r#"{"end":{"sum_received":{"bits_per_second":-1}}}"#,
            "{",
        ] {
            assert!(series::iperf(json).is_err());
        }
        assert_eq!(
            series::iperf(r#"{"end":{"sum_received":{"bits_per_second":1250000}}}"#)
                .unwrap()
                .value,
            1.25
        );
    }

    #[test]
    fn interrupted_baseline_cannot_confirm_an_improvement() {
        let mut before = sample(100);
        before.tools.push(ToolSample {
            tool: "iperf3".into(),
            result: "iperf3 error".into(),
            ..Default::default()
        });
        let report = render_comparison(&before, &sample(120));
        assert!(report.contains("before, iperf3"));
        assert!(report.contains("RESULT NOT CONFIRMED"));
    }

    #[test]
    fn failed_post_apply_iperf_is_unconfirmed_and_offers_rollback() {
        let before = sample(100);
        let mut after = sample(110);
        let error = run_bounded(Path::new("/bin/sleep"), &["5"], 1).unwrap_err();
        let timeout = ToolSample {
            tool: "iperf3".into(),
            result: format!("error: {error}"),
            ..Default::default()
        };
        assert!(timeout.result.contains("time limit exceeded"));
        after.tools.push(timeout);
        let report = render_comparison(&before, &after);
        assert!(report.contains("RESULT NOT CONFIRMED"));
        assert!(report.contains("sudo ht rollback latest"));
        assert!(report.contains("iperf3"));
        assert!(report.contains("CPU test: unconfirmed"));
        assert!(report.contains("Effect on TCP backlog: unconfirmed"));
    }

    #[test]
    fn both_exports_explain_unconfirmed_results() {
        let before = sample(100);
        let mut after = sample(150);
        after.network.passive_opens_delta = None;
        after.tools.push(ToolSample {
            tool: "wrk".into(),
            result: "error".into(),
            ..Default::default()
        });
        let json = export_json(&before, &after);
        assert_eq!(json["verdicts"]["CPU"], "unconfirmed");
        let md = export_markdown(&before, &after);
        assert!(
            md.contains("| CPU |") && md.contains("sudo ht rollback") && md.contains("no data")
        );
        assert!(!md.contains("Some("));
    }
    #[test]
    fn a_new_baseline_invalidates_the_previous_pair() {
        let dir = tempfile::tempdir().unwrap();
        let mut m = sample(10);
        store_baseline(dir.path(), &m).unwrap();
        store(dir.path(), "after.json", &m).unwrap();
        assert!(load_pair(dir.path()).is_ok());
        m.baseline_id = "different".into();
        store_baseline(dir.path(), &m).unwrap();
        assert!(load_pair(dir.path()).is_err());
    }
    #[test]
    fn latency_and_throughput_use_opposite_directions() {
        assert_eq!(judge(100., 110., true), "worse");
        assert_eq!(judge(100., 110., false), "better");
        assert_eq!(judge(100., 103., true), "no difference");
        assert_eq!(judge(0., 50., true), "unconfirmed");
    }
    #[test]
    fn zero_sync_lag_is_a_valid_baseline_but_zero_throughput_is_not() {
        assert_eq!(judge_tool("node sync lag", 0., 0.), "no difference");
        assert_eq!(judge_tool("node sync lag", 0., 5.), "worse");
        assert_eq!(judge_tool("node sync lag", 10., 5.), "better");
        assert_eq!(judge_tool("sysbench CPU", 0., 5.), "unconfirmed");
        assert!(lower_is_better("node RPC latency") && !lower_is_better("fio write"));
    }
    #[test]
    fn changed_target_invalidates_comparison() {
        let mut a = sample(100);
        let runs = vec![
            Reading {
                value: 10.,
                p95_us: None,
                p99_us: None
            };
            5
        ];
        a.tools.push(ToolSample {
            tool: "iperf3".into(),
            target: "localhost".into(),
            stats: Stats::from_readings(&runs, "Mbit/s"),
            runs,
            ..Default::default()
        });
        let mut b = a.clone();
        b.tools[0].target = "other".into();
        let report = render_comparison(&a, &b);
        assert!(report.contains("no paired measurement"));
        assert!(report.contains("Verdict: unconfirmed"));
    }
    #[test]
    fn missing_optional_benchmark_is_not_reported_as_failure() {
        let before = sample(100);
        let mut after = sample(100);
        after.tools.push(ToolSample {
            tool: "iperf3".into(),
            result: "not installed; skipped".into(),
            ..Default::default()
        });
        let report = render_comparison(&before, &after);
        assert!(!report.contains("RESULT NOT CONFIRMED"));
    }

    #[test]
    fn a_different_kernel_is_comparable_only_for_a_kernel_trial() {
        let mut before = sample(1000);
        before.kernel = Some("6.8.0-old".into());
        let mut after = sample(1100);
        after.kernel = Some("6.12.3-tw-low-latency".into());
        assert_eq!(compare(&before, &after), Comparison::Inconclusive);
        after.kernel_trial = true;
        assert_eq!(compare(&before, &after), Comparison::Better);
    }
}
