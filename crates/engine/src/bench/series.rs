//! Each series uses one fixed workload. Tail latencies come from individual
//! operations within a run, never from the five throughput measurements.
use super::{ToolSample, find_executable, run_bounded, safe_peer};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};
pub const RUNS: usize = 5;

#[derive(Default, Debug, Clone)]
pub struct Options {
    pub cpu_only: bool,
    pub iperf_peer: Option<String>,
    pub fio_scratch: bool,
    pub pgbench_db: Option<String>,
    pub wrk_url: Option<String>,
    /// Local execution-client JSON-RPC port (loopback only).
    pub node_rpc_port: Option<u16>,
    /// Local consensus-client beacon API port (loopback only).
    pub node_beacon_port: Option<u16>,
    /// Directory on the node's data mount for a temporary write test. Never the data directory.
    pub node_scratch_dir: Option<std::path::PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reading {
    pub value: f64,
    pub p95_us: Option<f64>,
    pub p99_us: Option<f64>,
}
impl Reading {
    fn new(value: f64) -> Self {
        Self {
            value,
            p95_us: None,
            p99_us: None,
        }
    }
    fn tails(value: f64, p95: f64, p99: f64) -> Self {
        Self {
            value,
            p95_us: Some(p95),
            p99_us: Some(p99),
        }
    }
    fn valid(&self) -> bool {
        self.value.is_finite()
            && self.value >= 0.
            && match (self.p95_us, self.p99_us) {
                (None, None) => true,
                (Some(a), Some(b)) => a >= 0. && a <= b && b.is_finite(),
                _ => false,
            }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stats {
    pub unit: String,
    pub median: f64,
    pub min: f64,
    pub max: f64,
    pub median_p95_us: Option<f64>,
    pub median_p99_us: Option<f64>,
}
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}
impl Stats {
    pub fn from_readings(readings: &[Reading], unit: &str) -> Option<Self> {
        if readings.len() != RUNS || !readings.iter().all(Reading::valid) {
            return None;
        }
        let mut rates: Vec<_> = readings.iter().map(|r| r.value).collect();
        rates.sort_by(f64::total_cmp);
        let tail = |f: fn(&Reading) -> Option<f64>| {
            readings
                .iter()
                .map(f)
                .collect::<Option<Vec<_>>>()
                .map(median)
        };
        Some(Self {
            unit: unit.into(),
            median: rates[RUNS / 2],
            min: rates[0],
            max: rates[RUNS - 1],
            median_p95_us: tail(|r| r.p95_us),
            median_p99_us: tail(|r| r.p99_us),
        })
    }
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{RUNS} runs, median {:.2} {}, range {:.2}–{:.2}",
            self.median, self.unit, self.min, self.max
        );
        if let (Some(a), Some(b)) = (self.median_p95_us, self.median_p99_us) {
            text.push_str(&format!(", latency p95 {a:.2} µs, p99 {b:.2} µs"));
        }
        text
    }
}

impl Options {
    pub fn warning(&self) -> Result<String> {
        ensure!(
            !self.cpu_only
                || !(self.fio_scratch
                    || self.iperf_peer.is_some()
                    || self.pgbench_db.is_some()
                    || self.wrk_url.is_some()
                    || self.node_rpc_port.is_some()
                    || self.node_beacon_port.is_some()
                    || self.node_scratch_dir.is_some()),
            "The --cpu-only mode cannot be combined with other loads"
        );
        let mut msg = String::from(
            "Five runs of each test may slow the server down. The built-in test loads one core.",
        );
        if !self.cpu_only {
            msg.push_str(" If installed, sysbench (CPU and memory) and cyclictest (scheduler latency) will run.");
        }
        if self.fio_scratch {
            msg.push_str(
                " fio: creates and directly reads five temporary 16 MiB files, one at a time.",
            );
        }
        if let Some(peer) = &self.iperf_peer {
            ensure!(
                safe_peer(peer) && !peer.starts_with('-'),
                "Invalid iperf3 address"
            );
            msg.push_str(&format!(
                " iperf3 can saturate the whole link to {peer} for 5 × 5 seconds."
            ));
        }
        if let Some(db) = &self.pgbench_db {
            ensure!(
                !db.is_empty()
                    && db.len() <= 63
                    && db.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
                "Give only the name of a local test database"
            );
            msg.push_str(&format!(
                " pgbench: 5 × 50 read transactions on the local test database {db}."
            ));
        }
        if let Some(url) = &self.wrk_url {
            let host = url
                .strip_prefix("http://")
                .or_else(|| url.strip_prefix("https://"))
                .unwrap_or("")
                .split('/')
                .next()
                .unwrap_or("");
            ensure!(
                url.len() <= 2048
                    && !host.is_empty()
                    && !url.contains(['@', '?', '#', '\\'])
                    && url.bytes().all(|b| b.is_ascii_graphic()),
                "An HTTP(S) URL without credentials, query parameters or fragments is required"
            );
            msg.push_str(&format!(" wrk: GET {url}, one connection, 5 × 2 seconds. Use only an approved test page without side effects."));
        }
        if let Some(port) = self.node_rpc_port {
            ensure!(port > 0, "Invalid node RPC port");
            msg.push_str(&format!(
                " Node RPC: 5 × 40 read-only eth_blockNumber calls to 127.0.0.1:{port}, plus 5 sync-lag samples one second apart."
            ));
        }
        if let Some(port) = self.node_beacon_port {
            ensure!(port > 0, "Invalid beacon API port");
            msg.push_str(&format!(
                " Beacon API: 5 read-only sync-status samples from 127.0.0.1:{port}, one second apart."
            ));
        }
        if let Some(dir) = &self.node_scratch_dir {
            ensure!(
                dir.is_absolute() && !crate::node::secrets::is_secret_path(dir),
                "The scratch directory must be an absolute path that does not look like key storage"
            );
            msg.push_str(&format!(
                " fio write test: five temporary 16 MiB files with fsync, one at a time, in a temporary directory under {} (removed afterwards). The data directory itself is never written to.",
                dir.display()
            ));
        }
        Ok(msg)
    }
}

pub(super) fn collect(options: &Options) -> Vec<ToolSample> {
    let mut out = Vec::new();
    if options.cpu_only {
        return out;
    }
    let mut add = |name: &str,
                   exe: &str,
                   target: &str,
                   unit: &str,
                   required: bool,
                   run: &dyn Fn(&Path) -> Result<Reading>| {
        let mut sample = ToolSample {
            tool: name.into(),
            target: target.into(),
            ..Default::default()
        };
        if let Some(path) = find_executable(exe) {
            for n in 1..=RUNS {
                match run(&path) {
                    Ok(r) if r.valid() => sample.runs.push(r),
                    Ok(_) => sample.errors.push(format!("run {n}: invalid metric")),
                    Err(e) => sample.errors.push(format!("run {n}: {e:#}")),
                }
            }
            sample.stats = Stats::from_readings(&sample.runs, unit);
            sample.result = match &sample.stats {
                Some(s) => s.summary(),
                None => format!(
                    "error, completed {}/{} — {}",
                    sample.runs.len(),
                    RUNS,
                    sample.errors.join(", ")
                ),
            };
        } else if required {
            sample.result = format!("error: {exe} is missing");
            sample.errors.push(sample.result.clone());
        } else {
            sample.result = "not installed, skipped".into();
        }
        out.push(sample);
    };
    add("sysbench CPU", "sysbench", "", "events/s", false, &|p| {
        sysbench(p, false)
    });
    add("sysbench memory", "sysbench", "", "MiB/s", false, &|p| {
        sysbench(p, true)
    });
    add(
        "cyclictest",
        "cyclictest",
        "",
        "µs (maximum)",
        false,
        &|p| {
            let text = execute(
                p,
                &[
                    "-v",
                    "-t1",
                    "--priority=1",
                    "--interval=1000",
                    "--loops=1000",
                    "--mlockall",
                ],
                RUN_LIMIT_SECS,
            )?;
            cyclic(&text)
        },
    );
    if let Some(peer) = &options.iperf_peer {
        add("iperf3", "iperf3", peer, "Mbit/s", true, &|p| {
            iperf(&execute(
                p,
                &["-c", peer, "-t", "5", "-P", "1", "-J"],
                RUN_LIMIT_SECS,
            )?)
        });
    }
    if options.fio_scratch {
        add("fio", "fio", "/tmp", "MiB/s", true, &fio);
    }
    if let Some(db) = &options.pgbench_db {
        add("pgbench", "pgbench", db, "transactions/s", true, &|p| {
            pgbench(p, db)
        });
    }
    if let Some(url) = &options.wrk_url {
        add("wrk", "wrk", url, "requests/s", true, &|p| wrk(p, url));
    }
    node_samples(options, &mut out);
    out
}

fn sample_from_runs(
    name: &str,
    target: &str,
    unit: &str,
    runs: Vec<Reading>,
    errors: Vec<String>,
) -> ToolSample {
    let mut sample = ToolSample {
        tool: name.into(),
        target: target.into(),
        runs,
        errors,
        ..Default::default()
    };
    if sample.errors.is_empty() {
        sample.stats = Stats::from_readings(&sample.runs, unit);
    }
    sample.result = match &sample.stats {
        Some(s) => s.summary(),
        None => format!(
            "error, completed {}/{} — {}",
            sample.runs.len(),
            RUNS,
            sample.errors.join(", ")
        ),
    };
    sample
}

/// Node metrics: RPC round-trip latency, sync lag and write latency on the data mount.
fn node_samples(options: &Options, out: &mut Vec<ToolSample>) {
    use crate::node::rpc;
    if let Some(port) = options.node_rpc_port {
        let (mut runs, mut errors) = (Vec::new(), Vec::new());
        for n in 1..=RUNS {
            match rpc::latency_series(port, 40) {
                Ok(v) => match (
                    rpc::percentile(&v, 50.0),
                    rpc::percentile(&v, 95.0),
                    rpc::percentile(&v, 99.0),
                ) {
                    (Some(a), Some(b), Some(c)) => runs.push(Reading::tails(a, b, c)),
                    _ => errors.push(format!("run {n}: invalid metric")),
                },
                Err(e) => errors.push(format!("run {n}: {e:#}")),
            }
        }
        let target = format!("127.0.0.1:{port}");
        out.push(sample_from_runs(
            "node RPC latency",
            &target,
            "µs (p50)",
            runs,
            errors,
        ));
        let (mut runs, mut errors) = (Vec::new(), Vec::new());
        for n in 1..=RUNS {
            match rpc::execution_state(port) {
                Ok(state) => runs.push(Reading::new(state.lag_blocks().unwrap_or(0) as f64)),
                Err(e) => errors.push(format!("run {n}: {e:#}")),
            }
            if n < RUNS {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        out.push(sample_from_runs(
            "node sync lag",
            &format!("execution {target}"),
            "blocks behind",
            runs,
            errors,
        ));
    }
    if let Some(port) = options.node_beacon_port {
        let (mut runs, mut errors) = (Vec::new(), Vec::new());
        for n in 1..=RUNS {
            match rpc::consensus_state(port) {
                Ok(state) => match state.sync_distance {
                    Some(d) => runs.push(Reading::new(d as f64)),
                    None => errors.push(format!("run {n}: no sync distance")),
                },
                Err(e) => errors.push(format!("run {n}: {e:#}")),
            }
            if n < RUNS {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        out.push(sample_from_runs(
            "node sync lag",
            &format!("beacon 127.0.0.1:{port}"),
            "slots behind",
            runs,
            errors,
        ));
    }
    if let Some(dir) = &options.node_scratch_dir {
        let mut sample = ToolSample {
            tool: "fio write".into(),
            target: dir.display().to_string(),
            ..Default::default()
        };
        match find_executable("fio") {
            None => {
                sample.result = "error: fio is missing".into();
                sample.errors.push(sample.result.clone());
            }
            Some(exe) => {
                for n in 1..=RUNS {
                    match fio_write(&exe, dir) {
                        Ok(r) if r.valid() => sample.runs.push(r),
                        Ok(_) => sample.errors.push(format!("run {n}: invalid metric")),
                        Err(e) => sample.errors.push(format!("run {n}: {e:#}")),
                    }
                }
                sample = sample_from_runs(
                    "fio write",
                    &sample.target,
                    "MiB/s",
                    sample.runs,
                    sample.errors,
                );
            }
        }
        out.push(sample);
    }
}

/// Writes only inside a fresh temporary directory under `dir`, after a free-space check.
fn fio_write(path: &Path, dir: &Path) -> Result<Reading> {
    ensure!(dir.is_dir(), "scratch directory does not exist");
    let (total, free) = crate::node::free_space(dir).context("could not read free space")?;
    ensure!(
        total > 0 && free >= 2 << 30 && free * 5 >= total,
        "not enough free space for a safe write test (needs 2 GiB and 20% free)"
    );
    let scratch = tempfile::Builder::new()
        .prefix(".tw-scratch-")
        .tempdir_in(dir)?;
    let file = scratch.path().join("write-test");
    let name = file.to_str().context("invalid path")?;
    let text = execute(
        path,
        &[
            "--name=tw-write",
            "--rw=write",
            "--bs=4k",
            "--ioengine=sync",
            "--direct=1",
            "--fsync=1",
            "--runtime=3",
            "--time_based",
            "--output-format=json",
            "--percentile_list=95:99",
            "--filename",
            name,
            "--size=16m",
        ],
        RUN_LIMIT_SECS,
    )?;
    let data: serde_json::Value = serde_json::from_str(&text)?;
    ensure!(
        number(&data, "/jobs/0/error")? == 0.,
        "fio reported an error"
    );
    let write = &data["jobs"][0]["write"];
    Ok(Reading::tails(
        number(write, "/bw_bytes")? / 1048576.,
        number(write, "/clat_ns/percentile/95.000000")? / 1000.,
        number(write, "/clat_ns/percentile/99.000000")? / 1000.,
    ))
}

/// A probe itself takes 1 to 5 s. The limit only stops a hung tool, so it leaves a slow or
/// busy host enough room to start and finish.
const RUN_LIMIT_SECS: u64 = 30;

fn execute(path: &Path, args: &[&str], seconds: u64) -> Result<String> {
    let (status, output) = run_bounded(path, args, seconds)?;
    ensure!(
        status.success(),
        "code {} — {}",
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .next()
            .unwrap_or("the program exited with an error")
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect::<String>()
    );
    Ok(String::from_utf8(output.stdout)?)
}
fn field(text: &str, prefix: &str) -> Result<f64> {
    let token = text
        .lines()
        .find_map(|l| l.trim().strip_prefix(prefix))
        .and_then(|s| s.split_whitespace().next())
        .context("no final metric")?;
    Ok(token.parse()?)
}
fn percentile(bins: &[(f64, u64)], total: u64, pct: u64) -> Result<f64> {
    ensure!(total > 0, "no latency measurements");
    let mut count = 0;
    for &(value, n) in bins {
        count += n;
        if count >= (total * pct).div_ceil(100) {
            return Ok(value);
        }
    }
    anyhow::bail!("incomplete latency histogram")
}
fn sysbench(path: &Path, memory: bool) -> Result<Reading> {
    let (task, arg) = if memory {
        ("memory", "--memory-total-size=1T")
    } else {
        ("cpu", "--cpu-max-prime=20000")
    };
    let text = execute(
        path,
        &[
            task,
            "--threads=1",
            "--time=2",
            "--histogram=on",
            arg,
            "run",
        ],
        RUN_LIMIT_SECS,
    )?;
    let value = if memory {
        text.lines()
            .find(|l| l.contains("MiB/sec"))
            .and_then(|l| l.split_once('('))
            .and_then(|(_, r)| r.split_whitespace().next())
            .context("no memory speed")?
            .parse()?
    } else {
        field(&text, "events per second:")?
    };
    let bins: Vec<_> = text
        .lines()
        .filter_map(|l| {
            let (ms, counts) = l.split_once('|')?;
            Some((
                ms.trim().parse::<f64>().ok()? * 1000.,
                counts.split_whitespace().last()?.parse().ok()?,
            ))
        })
        .collect();
    let total = bins.iter().map(|b| b.1).sum();
    Ok(Reading::tails(
        value,
        percentile(&bins, total, 95)?,
        percentile(&bins, total, 99)?,
    ))
}
fn cyclic(text: &str) -> Result<Reading> {
    // Verbose mode gives one row per cycle, including outliers beyond histogram limits.
    let mut bins = Vec::new();
    for row in text.lines() {
        let Some(row) = row.trim().strip_prefix("0:") else {
            continue;
        };
        let (index, us) = row.split_once(':').context("incomplete cyclictest data")?;
        ensure!(
            index.trim().parse::<usize>()? == bins.len(),
            "a cyclictest cycle was skipped"
        );
        bins.push((us.trim().parse::<u64>()? as f64, 1));
    }
    ensure!(
        bins.len() == 1000,
        "completed {} of 1000 cycles",
        bins.len()
    );
    bins.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(Reading::tails(
        bins[999].0,
        percentile(&bins, 1000, 95)?,
        percentile(&bins, 1000, 99)?,
    ))
}
pub(super) fn iperf(text: &str) -> Result<Reading> {
    let data: serde_json::Value = serde_json::from_str(text)?;
    ensure!(
        data.get("error").is_none(),
        "iperf3 reported a measurement failure"
    );
    let rate = number(&data, "/end/sum_received/bits_per_second")?;
    ensure!(rate >= 0., "speed error");
    Ok(Reading::new(rate / 1e6))
}
fn number(json: &serde_json::Value, key: &str) -> Result<f64> {
    json.pointer(key)
        .and_then(|n| n.as_f64())
        .with_context(|| format!("no metric {key}"))
}
fn fio(path: &Path) -> Result<Reading> {
    let mut scratch = tempfile::NamedTempFile::new_in("/tmp")?;
    let block = [0u8; 65536];
    for _ in 0..256 {
        scratch.write_all(&block)?;
    }
    scratch.as_file().sync_all()?;
    let name = scratch.path().to_str().context("invalid path")?;
    let text = execute(
        path,
        &[
            "--name=tw-read",
            "--readonly",
            "--rw=read",
            "--bs=4k",
            "--ioengine=sync",
            "--direct=1",
            "--runtime=3",
            "--time_based",
            "--output-format=json",
            "--percentile_list=95:99",
            "--filename",
            name,
            "--size=16m",
        ],
        RUN_LIMIT_SECS,
    )?;
    let data: serde_json::Value = serde_json::from_str(&text)?;
    ensure!(
        number(&data, "/jobs/0/error")? == 0.,
        "fio reported an error"
    );
    let read = &data["jobs"][0]["read"];
    Ok(Reading::tails(
        number(read, "/bw_bytes")? / 1048576.,
        number(read, "/clat_ns/percentile/95.000000")? / 1000.,
        number(read, "/clat_ns/percentile/99.000000")? / 1000.,
    ))
}
fn pgbench(path: &Path, db: &str) -> Result<Reading> {
    let dir = tempfile::tempdir_in("/tmp")?;
    let prefix = dir.path().join("latency");
    let log = format!("--log-prefix={}", prefix.display());
    let text = execute(
        path,
        &[
            "-h",
            "/var/run/postgresql",
            "-p",
            "5432",
            "-U",
            "root",
            "-n",
            "-S",
            "-c",
            "1",
            "-t",
            "50",
            "-l",
            &log,
            db,
        ],
        RUN_LIMIT_SECS,
    )?;
    let mut bins = Vec::new();
    for file in fs::read_dir(dir.path())? {
        for row in fs::read_to_string(file?.path())?.lines() {
            let us = row
                .split_whitespace()
                .nth(2)
                .context("incomplete pgbench log")?
                .parse::<u64>()?;
            bins.push((us as f64, 1));
        }
    }
    ensure!(bins.len() == 50, "expected 50 transactions");
    bins.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(Reading::tails(
        field(&text, "tps =")?,
        percentile(&bins, 50, 95)?,
        percentile(&bins, 50, 99)?,
    ))
}
fn wrk(path: &Path, url: &str) -> Result<Reading> {
    let mut lua = tempfile::NamedTempFile::new_in("/tmp")?;
    lua.write_all(
        br#"done = function(summary, latency, requests)
  print("tw95 " .. latency:percentile(95))
  print("tw99 " .. latency:percentile(99))
end
"#,
    )?;
    let text = execute(
        path,
        &[
            "-t1",
            "-c1",
            "-d2s",
            "--timeout",
            "2s",
            "-s",
            lua.path().to_str().context("invalid path")?,
            url,
        ],
        RUN_LIMIT_SECS,
    )?;
    ensure!(
        !text.contains("Socket errors")
            && !text.contains("Non-2xx")
            && field(&text, "Requests/sec:")? > 0.,
        "HTTP response error"
    );
    Ok(Reading::tails(
        field(&text, "Requests/sec:")?,
        field(&text, "tw95 ")?,
        field(&text, "tw99 ")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn five_runs_only_with_per_run_tail_statistics() {
        let mut readings = [8., 3., 20., 1., 6.].map(|v| Reading::tails(v, v + 1., v + 2.));
        assert!(Stats::from_readings(&readings[..4], "ms").is_none());
        let stats = Stats::from_readings(&readings, "ms").unwrap();
        assert_eq!((stats.min, stats.median, stats.max), (1., 6., 20.));
        assert_eq!(
            (stats.median_p95_us, stats.median_p99_us),
            (Some(7.), Some(8.))
        );
        readings[0].value = f64::NAN;
        assert!(Stats::from_readings(&readings, "ms").is_none());
    }

    #[test]
    fn cyclic_uses_all_samples_including_high_outliers() {
        let rows = (0..1000)
            .map(|i| format!(" 0: {i}: {}\n", if i == 999 { 19000 } else { i + 1 }))
            .collect::<String>();
        let sample = cyclic(&rows).unwrap();
        assert_eq!(sample.p95_us, Some(950.));
        assert_eq!(sample.p99_us, Some(990.));
        assert_eq!(sample.value, 19000.);
        assert!(cyclic(&rows.replace(" 0: 999: 19000", "")).is_err());
    }

    #[test]
    fn workload_requires_explicit_non_credential_targets() {
        for bad in [
            "postgres://me:pw@server/db",
            "dbname=x",
            "--init",
            "a/b",
            "",
        ] {
            let config = Options {
                pgbench_db: Some(bad.into()),
                ..Default::default()
            };
            assert!(config.warning().is_err());
        }
        for bad in [
            "file:///etc/passwd",
            "https://me:pw@localhost/",
            "http://example/?key=123",
            "http://",
            "--script",
        ] {
            let config = Options {
                wrk_url: Some(bad.into()),
                ..Default::default()
            };
            assert!(config.warning().is_err());
        }
        let config = Options {
            pgbench_db: Some("twbench".into()),
            wrk_url: Some("http://127.0.0.1:18080/".into()),
            ..Default::default()
        };
        let msg = config.warning().unwrap();
        assert!(msg.contains("twbench") && msg.contains("127.0.0.1"));
        assert!(
            Options {
                cpu_only: true,
                ..config
            }
            .warning()
            .is_err()
        );
    }
}

#[cfg(test)]
mod node_tests {
    use super::*;
    use std::{
        io::{BufRead, Read, Write},
        net::TcpListener,
    };

    fn mock_node() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut len = 0usize;
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let result = if body.contains("eth_syncing") {
                    r#"{"currentBlock":"0x10","highestBlock":"0x12"}"#
                } else if body.contains("net_peerCount") {
                    r#""0x8""#
                } else {
                    r#""0x10""#
                };
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.0 200 OK\r\n\r\n{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{result}}}"
                );
            }
        });
        port
    }

    #[test]
    fn node_rpc_series_has_five_runs_percentiles_and_lag() {
        let port = mock_node();
        let options = Options {
            node_rpc_port: Some(port),
            ..Options::default()
        };
        let mut out = Vec::new();
        node_samples(&options, &mut out);
        let latency = out.iter().find(|t| t.tool == "node RPC latency").unwrap();
        assert_eq!(latency.runs.len(), RUNS, "{:?}", latency.errors);
        let stats = latency.stats.as_ref().unwrap();
        assert!(stats.median_p95_us.unwrap() <= stats.median_p99_us.unwrap());
        let lag = out.iter().find(|t| t.tool == "node sync lag").unwrap();
        assert_eq!(lag.stats.as_ref().unwrap().median, 2.0);
    }

    #[test]
    fn closed_node_port_is_an_error_never_a_result() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let options = Options {
            node_rpc_port: Some(port),
            ..Options::default()
        };
        let mut out = Vec::new();
        node_samples(&options, &mut out);
        for sample in &out {
            assert!(sample.stats.is_none(), "{}", sample.tool);
            assert!(!sample.errors.is_empty());
        }
    }

    #[test]
    fn scratch_dir_must_not_look_like_key_storage() {
        let mut options = Options {
            node_scratch_dir: Some("/data/validators".into()),
            ..Options::default()
        };
        assert!(options.warning().is_err());
        options.node_scratch_dir = Some("relative".into());
        assert!(options.warning().is_err());
        options.node_scratch_dir = Some("/data".into());
        assert!(options.warning().unwrap().contains("never written to"));
    }

    #[test]
    fn node_options_cannot_mix_with_cpu_only() {
        let options = Options {
            cpu_only: true,
            node_rpc_port: Some(8545),
            ..Options::default()
        };
        assert!(options.warning().is_err());
    }
}
