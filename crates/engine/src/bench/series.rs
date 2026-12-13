//! Each series uses one fixed workload. Tail latencies come from individual
//! operations within a run, never from the five throughput measurements.
use super::{ToolSample, find_executable, run_bounded, safe_peer};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};
pub const RUNS: usize = 5;

#[derive(Default, Debug)]
pub struct Options {
    pub cpu_only: bool,
    pub iperf_peer: Option<String>,
    pub fio_scratch: bool,
    pub pgbench_db: Option<String>,
    pub wrk_url: Option<String>,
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
            "{RUNS} прогонов, медиана {:.2} {}, диапазон {:.2}–{:.2}",
            self.median, self.unit, self.min, self.max
        );
        if let (Some(a), Some(b)) = (self.median_p95_us, self.median_p99_us) {
            text.push_str(&format!(", задержка p95 {a:.2} мкс, p99 {b:.2} мкс"));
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
                    || self.wrk_url.is_some()),
            "Режим --cpu-only нельзя сочетать с другими нагрузками"
        );
        let mut msg = String::from(
            "Пять прогонов каждого теста могут замедлить работу сервера. Встроенный тест загружает одно ядро.",
        );
        if !self.cpu_only {
            msg.push_str(" При наличии программ запустятся sysbench (CPU и память) и cyclictest (задержка планировщика).");
        }
        if self.fio_scratch {
            msg.push_str(
                " fio: создание и прямое чтение пяти временных файлов по 16 МиБ, по одному за раз.",
            );
        }
        if let Some(peer) = &self.iperf_peer {
            ensure!(
                safe_peer(peer) && !peer.starts_with('-'),
                "Недопустимый адрес iperf3"
            );
            msg.push_str(&format!(
                " iperf3 может занять весь канал до {peer} на 5 × 5 секунд."
            ));
        }
        if let Some(db) = &self.pgbench_db {
            ensure!(
                !db.is_empty()
                    && db.len() <= 63
                    && db.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
                "Укажите только имя локальной тестовой базы"
            );
            msg.push_str(&format!(
                " pgbench: 5 × 50 транзакций чтения локальной тестовой базы {db}."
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
                "Нужен HTTP(S) URL без учётных данных, параметров и фрагментов"
            );
            msg.push_str(&format!(" wrk: GET {url}, одно соединение, 5 × 2 секунды. Используйте только разрешённую тестовую страницу без побочных действий."));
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
                    Ok(_) => sample
                        .errors
                        .push(format!("прогон {n}: некорректная метрика")),
                    Err(e) => sample.errors.push(format!("прогон {n}: {e:#}")),
                }
            }
            sample.stats = Stats::from_readings(&sample.runs, unit);
            sample.result = match &sample.stats {
                Some(s) => s.summary(),
                None => format!(
                    "ошибка, завершено {}/{} — {}",
                    sample.runs.len(),
                    RUNS,
                    sample.errors.join(", ")
                ),
            };
        } else if required {
            sample.result = format!("ошибка: отсутствует {exe}");
            sample.errors.push(sample.result.clone());
        } else {
            sample.result = "не установлен, пропущен".into();
        }
        out.push(sample);
    };
    add(
        "sysbench CPU",
        "sysbench",
        "",
        "событий/с",
        false,
        &|p| sysbench(p, false),
    );
    add(
        "sysbench память",
        "sysbench",
        "",
        "МиБ/с",
        false,
        &|p| sysbench(p, true),
    );
    add(
        "cyclictest",
        "cyclictest",
        "",
        "мкс (максимум)",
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
                8,
            )?;
            cyclic(&text)
        },
    );
    if let Some(peer) = &options.iperf_peer {
        add("iperf3", "iperf3", peer, "Mbit/s", true, &|p| {
            iperf(&execute(p, &["-c", peer, "-t", "5", "-P", "1", "-J"], 8)?)
        });
    }
    if options.fio_scratch {
        add("fio", "fio", "/tmp", "МиБ/с", true, &fio);
    }
    if let Some(db) = &options.pgbench_db {
        add(
            "pgbench",
            "pgbench",
            db,
            "транзакций/с",
            true,
            &|p| pgbench(p, db),
        );
    }
    if let Some(url) = &options.wrk_url {
        add("wrk", "wrk", url, "запросов/с", true, &|p| {
            wrk(p, url)
        });
    }
    out
}

fn execute(path: &Path, args: &[&str], seconds: u64) -> Result<String> {
    let (status, output) = run_bounded(path, args, seconds)?;
    ensure!(
        status.success(),
        "код {} — {}",
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .next()
            .unwrap_or("программа завершилась с ошибкой")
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
        .context("нет итоговой метрики")?;
    Ok(token.parse()?)
}
fn percentile(bins: &[(f64, u64)], total: u64, pct: u64) -> Result<f64> {
    ensure!(total > 0, "нет измерений задержки");
    let mut count = 0;
    for &(value, n) in bins {
        count += n;
        if count >= (total * pct).div_ceil(100) {
            return Ok(value);
        }
    }
    anyhow::bail!("неполная гистограмма задержки")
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
        8,
    )?;
    let value = if memory {
        text.lines()
            .find(|l| l.contains("MiB/sec"))
            .and_then(|l| l.split_once('('))
            .and_then(|(_, r)| r.split_whitespace().next())
            .context("нет скорости памяти")?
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
        let (index, us) = row.split_once(':').context("неполные данные cyclictest")?;
        ensure!(
            index.trim().parse::<usize>()? == bins.len(),
            "пропущен цикл cyclictest"
        );
        bins.push((us.trim().parse::<u64>()? as f64, 1));
    }
    ensure!(
        bins.len() == 1000,
        "выполнено {} из 1000 циклов",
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
    ensure!(data.get("error").is_none(), "iperf3 сообщил о сбое замера");
    let rate = number(&data, "/end/sum_received/bits_per_second")?;
    ensure!(rate >= 0., "ошибка скорости");
    Ok(Reading::new(rate / 1e6))
}
fn number(json: &serde_json::Value, key: &str) -> Result<f64> {
    json.pointer(key)
        .and_then(|n| n.as_f64())
        .with_context(|| format!("нет метрики {key}"))
}
fn fio(path: &Path) -> Result<Reading> {
    let mut scratch = tempfile::NamedTempFile::new_in("/tmp")?;
    let block = [0u8; 65536];
    for _ in 0..256 {
        scratch.write_all(&block)?;
    }
    scratch.as_file().sync_all()?;
    let name = scratch.path().to_str().context("неверный путь")?;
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
        8,
    )?;
    let data: serde_json::Value = serde_json::from_str(&text)?;
    ensure!(
        number(&data, "/jobs/0/error")? == 0.,
        "fio сообщил об ошибке"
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
        8,
    )?;
    let mut bins = Vec::new();
    for file in fs::read_dir(dir.path())? {
        for row in fs::read_to_string(file?.path())?.lines() {
            let us = row
                .split_whitespace()
                .nth(2)
                .context("неполный журнал pgbench")?
                .parse::<u64>()?;
            bins.push((us as f64, 1));
        }
    }
    ensure!(bins.len() == 50, "ожидалось 50 транзакций");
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
            lua.path().to_str().context("неверный путь")?,
            url,
        ],
        8,
    )?;
    ensure!(
        !text.contains("Socket errors")
            && !text.contains("Non-2xx")
            && field(&text, "Requests/sec:")? > 0.,
        "ошибка ответа HTTP"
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
