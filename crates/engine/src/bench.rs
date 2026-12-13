//! Bounded, single-thread synthetic CPU benchmark; it does not touch storage or network.
use crate::{HostScan, scan::ListenerQueue};
use serde::{Deserialize, Serialize};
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
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SettingsSnapshot {
    pub swappiness: Option<String>,
    pub hugepages: Option<String>,
    pub cpu_governors: BTreeMap<String, String>,
    pub io_schedulers: BTreeMap<String, String>,
    pub irq_total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSample {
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
    let mut scores = Vec::with_capacity(3);
    let mut operations = 0u64;
    for round in 0..3u64 {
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
    scores.sort_unstable();
    Measurement {
        created_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        architecture: scan.architecture.clone(),
        kernel: scan.kernel.clone(),
        cpu_model: scan.cpu_model.clone(),
        elapsed_micros: elapsed.as_micros(),
        operations,
        operations_per_second: scores[1],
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

/// Runs only bounded, fixed-argument benchmarks. `--fio-scratch` opts in to a
/// 16 MiB temporary scratch-file write; no block device is ever opened.
pub fn run_optional_tools(iperf_peer: Option<&str>, fio_scratch: bool) -> Vec<ToolSample> {
    let mut samples = Vec::new();
    samples.push(run_fixed(
        "sysbench",
        "sysbench",
        &[
            "cpu",
            "--threads=1",
            "--time=5",
            "--cpu-max-prime=20000",
            "run",
        ],
        8,
    ));
    samples.push(run_fixed(
        "cyclictest",
        "cyclictest",
        &[
            "--priority=1",
            "--interval=1000",
            "--loops=3000",
            "--mlockall",
        ],
        8,
    ));
    if let Some(peer) = iperf_peer {
        if safe_peer(peer) {
            samples.push(run_fixed(
                "iperf3",
                "iperf3",
                &["-c", peer, "-t", "5", "-P", "1", "-J"],
                8,
            ));
        } else {
            samples.push(ToolSample {
                tool: "iperf3".into(),
                result: "пропущен: неверное имя узла/адрес".into(),
            });
        }
    } else {
        samples.push(ToolSample {
            tool: "iperf3".into(),
            result: "не запускался: задайте peer явно через --iperf-peer".into(),
        });
    }
    if fio_scratch {
        samples.push(run_fio_scratch());
    } else {
        samples.push(ToolSample { tool: "fio".into(), result: "не запускался: для записи scratch-файла укажите --fio-scratch; блочные устройства не открываются".into() });
    }
    samples
}

fn safe_peer(peer: &str) -> bool {
    !peer.is_empty()
        && peer.len() <= 253
        && peer
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'_'))
}

fn iperf_summary(stdout: &[u8]) -> String {
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(stdout) else {
        return "ошибка: iperf3 не вернул полный JSON".into();
    };
    // An interrupted client can return partial counters along with an error.
    if data.get("error").is_some() {
        return "ошибка: iperf3 сообщил о сбое замера".into();
    }
    match data
        .pointer("/end/sum_received/bits_per_second")
        .and_then(|v| v.as_f64())
    {
        Some(bps) if bps >= 0.0 => format!("получено {:.2} Mbit/s за 5 секунд", bps / 1_000_000.0),
        _ => "ошибка: iperf3 не вернул скорость приёма".into(),
    }
}

fn run_fixed(name: &str, executable: &str, args: &[&str], limit_secs: u64) -> ToolSample {
    let Some(path) = find_executable(executable) else {
        return ToolSample {
            tool: name.into(),
            result: "не установлен; пропущен".into(),
        };
    };
    match run_bounded(&path, args, limit_secs) {
        Ok((status, output)) if status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            let summary = match name {
                "iperf3" => Some(iperf_summary(&output.stdout)),
                "fio" => serde_json::from_slice::<serde_json::Value>(&output.stdout)
                    .ok()
                    .and_then(|v| v.pointer("/jobs/0/read/bw_bytes").and_then(|n| n.as_f64()))
                    .map(|bps| format!("чтение scratch-файла {:.2} MiB/s", bps / 1_048_576.0)),
                "cyclictest" => cyclictest_summary(&text, &String::from_utf8_lossy(&output.stderr)),
                _ => {
                    let lines = text
                        .lines()
                        .filter(|l| l.contains("events per second") || l.contains("Max Latencies"))
                        .take(4)
                        .collect::<Vec<_>>()
                        .join("; ");
                    (!lines.is_empty()).then_some(lines)
                }
            }
            .unwrap_or_else(|| "завершён; итоговая метрика не распознана".into());
            ToolSample {
                tool: name.into(),
                result: if summary.is_empty() {
                    "завершён; метрика в стандартном выводе не распознана".into()
                } else {
                    summary
                },
            }
        }
        Ok((status, output)) => ToolSample {
            tool: name.into(),
            result: format!(
                "код {}; {}",
                status.code().unwrap_or(-1),
                String::from_utf8_lossy(&output.stderr)
                    .lines()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        },
        Err(error) => ToolSample {
            tool: name.into(),
            result: format!("ошибка запуска/таймаут: {error}"),
        },
    }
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
    let mut child = Command::new(path)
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
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "превышен лимит времени",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn cyclictest_summary(stdout: &str, stderr: &str) -> Option<String> {
    stdout
        .split(['\r', '\n'])
        .chain(stderr.split(['\r', '\n']))
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            let value_after = |key: &str| {
                fields.iter().enumerate().find_map(|(index, field)| {
                    if *field == key {
                        fields.get(index + 1)?.parse::<u64>().ok()
                    } else {
                        field.strip_prefix(key)?.parse::<u64>().ok()
                    }
                })
            };
            let cycles = value_after("C:")?;
            let maximum = value_after("Max:")?;
            (cycles > 0).then(|| format!("максимальная задержка: {maximum} мкс ({cycles} циклов)"))
        })
        .next_back()
}

fn run_fio_scratch() -> ToolSample {
    let Some(path) = find_executable("fio") else {
        return ToolSample {
            tool: "fio".into(),
            result: "не установлен; пропущен".into(),
        };
    };
    let scratch = std::env::temp_dir().join(format!("tunewright-fio-{}.tmp", std::process::id()));
    let created = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&scratch)?;
        let block = [0u8; 64 * 1024];
        for _ in 0..256 {
            file.write_all(&block)?;
        }
        file.sync_all()
    })();
    if let Err(error) = created {
        let _ = fs::remove_file(&scratch);
        return ToolSample {
            tool: "fio".into(),
            result: format!("scratch-файл не создан: {error}"),
        };
    }
    let filename = scratch.to_string_lossy().into_owned();
    let result = match run_bounded(
        &path,
        &[
            "--name=tw-read",
            "--rw=read",
            "--bs=4k",
            "--ioengine=sync",
            "--direct=1",
            "--runtime=3",
            "--time_based",
            "--output-format=json",
            "--readonly",
            "--filename",
            &filename,
            "--size=16m",
        ],
        8,
    ) {
        Ok((status, output)) if status.success() => {
            let rate = serde_json::from_slice::<serde_json::Value>(&output.stdout)
                .ok()
                .and_then(|v| v.pointer("/jobs/0/read/bw_bytes").and_then(|n| n.as_f64()));
            ToolSample {
                tool: "fio".into(),
                result: rate
                    .map(|v| format!("чтение scratch-файла {:.2} MiB/s", v / 1_048_576.0))
                    .unwrap_or_else(|| "завершён; итоговая метрика не распознана".into()),
            }
        }
        Ok((status, output)) => ToolSample {
            tool: "fio".into(),
            result: format!(
                "код {}; {}",
                status.code().unwrap_or(-1),
                String::from_utf8_lossy(&output.stderr)
                    .lines()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        },
        Err(error) => ToolSample {
            tool: "fio".into(),
            result: format!("ошибка/таймаут: {error}"),
        },
    };
    let _ = fs::remove_file(scratch);
    result
}

pub fn store_baseline(root: &Path, measurement: &Measurement) -> anyhow::Result<()> {
    let dir = root.join("var/lib/tunewright/benchmarks");
    fs::create_dir_all(&dir)?;
    let temp = dir.join(format!(".baseline-{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    use std::io::Write;
    file.write_all(&serde_json::to_vec_pretty(measurement)?)?;
    file.sync_all()?;
    fs::rename(temp, dir.join("baseline.json"))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn load_baseline(root: &Path) -> anyhow::Result<Measurement> {
    Ok(serde_json::from_slice(&fs::read(
        root.join("var/lib/tunewright/benchmarks/baseline.json"),
    )?)?)
}

pub fn matches_host(measurement: &Measurement, scan: &HostScan) -> bool {
    measurement.architecture == scan.architecture
        && measurement.kernel == scan.kernel
        && measurement.cpu_model == scan.cpu_model
}

pub fn compare(before: &Measurement, after: &Measurement) -> Comparison {
    if before.architecture != after.architecture
        || before.kernel != after.kernel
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

pub fn render_comparison(before: &Measurement, after: &Measurement) -> String {
    let percent = if before.operations_per_second == 0 {
        0.0
    } else {
        (after.operations_per_second as f64 / before.operations_per_second as f64 - 1.0) * 100.0
    };
    let failed_tools: Vec<_> = [("до", before), ("после", after)]
        .into_iter()
        .flat_map(|(phase, measurement)| {
            measurement
                .tools
                .iter()
                .filter(|tool| benchmark_failed(tool))
                .map(move |tool| format!("{phase}, {}: {}", tool.tool, tool.result))
        })
        .collect();
    let verdict = if failed_tools.is_empty() {
        match compare(before, after) {
            Comparison::Better => "лучше",
            Comparison::Worse => "хуже",
            Comparison::Neutral => "без заметной разницы",
            Comparison::Inconclusive => "недостаточно сопоставимых данных",
        }
    } else {
        "не подтверждено"
    };
    let network = if failed_tools.is_empty() {
        compare_network(&before.network, &after.network)
    } else {
        "не подтверждено"
    };
    let mut output = String::new();
    if !failed_tools.is_empty() {
        output.push_str("РЕЗУЛЬТАТ НЕ ПОДТВЕРЖДЁН: один или несколько замеров завершились ошибкой. Не считайте изменение успешным. Проверьте причину; для возврата выполните `sudo tw rollback latest`.\n");
        for failure in &failed_tools {
            output.push_str(&format!("Ошибка замера — {failure}\n"));
        }
    }
    output.push_str(&format!(
        "Синтетический однопоточный CPU-тест: {verdict}{}.\nДо: {} операций/с; после: {} операций/с.\nЭффект на TCP backlog: {network}\nОкна: overflow {:?}/{:?}; passive opens {:?}/{:?}.\nОкна короткие и не создают контролируемую нагрузку; при различии трафика или слушателей вывод неопределённый. CPU-тест не предсказывает ускорение приложения.\n",
        if failed_tools.is_empty() { format!(" ({percent:+.1}%)") } else { String::new() },
        before.operations_per_second,
        after.operations_per_second,
        before.network.listen_overflows_delta,
        after.network.listen_overflows_delta,
        before.network.passive_opens_delta,
        after.network.passive_opens_delta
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
                old.unwrap_or("неизвестно"),
                new.unwrap_or("неизвестно")
            ));
        }
    }
    output.push_str(&format!("CPU governor: {}; I/O scheduler: {}; IRQ total до/после: {}/{}. Значения подтверждают только изменение параметров/счётчиков, не улучшение задержки. Эффект физического CPU, IRQ и накопителя в QEMU не проверен.\n", if before.settings.cpu_governors != after.settings.cpu_governors { "изменён" } else { "без изменения" }, if before.settings.io_schedulers != after.settings.io_schedulers { "изменён" } else { "без изменения" }, before.settings.irq_total, after.settings.irq_total));
    for new in &after.tools {
        let old = before
            .tools
            .iter()
            .find(|item| item.tool == new.tool)
            .map(|item| item.result.as_str())
            .unwrap_or("нет парного замера");
        output.push_str(&format!(
            "{}: до [{}], после [{}]\n",
            new.tool, old, new.result
        ));
    }
    output
}

fn benchmark_failed(sample: &ToolSample) -> bool {
    if sample.result.contains("не установлен")
        || sample.result.contains("не запускался")
        || sample.result.contains("пропущен")
    {
        return false;
    }
    sample.result.starts_with("ошибка")
        || sample.result.starts_with("код ")
        || sample.result.contains("итоговая метрика не распознана")
        || sample
            .result
            .contains("метрика в стандартном выводе не распознана")
        || (sample.tool == "iperf3" && !sample.result.contains("Mbit/s за 5 секунд"))
}

pub fn compare_network(before: &NetworkSample, after: &NetworkSample) -> &'static str {
    let (Some(old_overflows), Some(old_opens), Some(new_overflows), Some(new_opens)) = (
        before.listen_overflows_delta,
        before.passive_opens_delta,
        after.listen_overflows_delta,
        after.passive_opens_delta,
    ) else {
        return "недостаточно данных";
    };
    if old_opens == 0 || new_opens == 0 {
        return "недостаточно сетевой нагрузки для сравнения";
    }
    let load_delta = old_opens.abs_diff(new_opens) as f64 / old_opens.max(new_opens) as f64;
    if load_delta > 0.20 {
        return "неопределённо: входящая нагрузка различалась более чем на 20%";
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
        return "неопределённо: изменился процесс или порт слушателя";
    }
    let old_rate = old_overflows as f64 / old_opens as f64;
    let new_rate = new_overflows as f64 / new_opens as f64;
    if old_rate > 0.0 && new_rate == 0.0 {
        "переполнения не наблюдались в повторном окне при сопоставимой нагрузке"
    } else if old_rate > 0.0 && new_rate < old_rate * 0.9 {
        "меньше переполнений на passive open; повторите замер несколько раз"
    } else if new_rate > old_rate * 1.1 {
        "хуже: доля переполнений выросла"
    } else {
        "без заметного изменения в коротком окне"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(score: u64) -> Measurement {
        Measurement {
            created_unix: 1,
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
        assert!(compare_network(&old, &new).contains("переполнения не наблюдались"));
        new.passive_opens_delta = Some(0);
        assert!(compare_network(&old, &new).contains("недостаточно"));
        old.passive_opens_delta = Some(100);
        new.passive_opens_delta = Some(500);
        assert!(compare_network(&old, &new).contains("различалась"));
    }

    #[test]
    fn cyclictest_summary_reports_maximum_latency_line() {
        let summary = cyclictest_summary(
            "T: 0 P:1 I:1000 C:8 Min: 2 Avg: 4 Max: 9\rT: 0 P:1 I:1000 C:3000 Min: 2 Avg: 4 Max: 12",
            "",
        );
        assert_eq!(
            summary.as_deref(),
            Some("максимальная задержка: 12 мкс (3000 циклов)")
        );
        assert!(cyclictest_summary("T: 0 P:1 I:1000 C:0 Min: 1000000 Max: 0", "").is_none());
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
            assert!(iperf_summary(json.as_bytes()).starts_with("ошибка"));
        }
        assert_eq!(
            iperf_summary(br#"{"end":{"sum_received":{"bits_per_second":1250000}}}"#),
            "получено 1.25 Mbit/s за 5 секунд"
        );
    }

    #[test]
    fn interrupted_baseline_cannot_confirm_an_improvement() {
        let mut before = sample(100);
        before.tools.push(ToolSample {
            tool: "iperf3".into(),
            result: iperf_summary(b"{}"),
        });
        let report = render_comparison(&before, &sample(120));
        assert!(report.contains("до, iperf3"));
        assert!(report.contains("РЕЗУЛЬТАТ НЕ ПОДТВЕРЖДЁН"));
    }

    #[test]
    fn failed_post_apply_iperf_is_unconfirmed_and_offers_rollback() {
        let before = sample(100);
        let mut after = sample(110);
        let timeout = run_fixed("iperf3", "sleep", &["5"], 1);
        assert!(timeout.result.contains("превышен лимит времени"));
        after.tools.push(timeout);
        let report = render_comparison(&before, &after);
        assert!(report.contains("РЕЗУЛЬТАТ НЕ ПОДТВЕРЖДЁН"));
        assert!(report.contains("sudo tw rollback latest"));
        assert!(report.contains("iperf3"));
        assert!(report.contains("CPU-тест: не подтверждено"));
        assert!(report.contains("Эффект на TCP backlog: не подтверждено"));
    }

    #[test]
    fn missing_optional_benchmark_is_not_reported_as_failure() {
        let before = sample(100);
        let mut after = sample(100);
        after.tools.push(ToolSample {
            tool: "iperf3".into(),
            result: "не установлен; пропущен".into(),
        });
        let report = render_comparison(&before, &after);
        assert!(!report.contains("РЕЗУЛЬТАТ НЕ ПОДТВЕРЖДЁН"));
    }
}
