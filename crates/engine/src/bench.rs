//! Bounded, single-thread synthetic CPU benchmark; it does not touch storage or network.
use crate::{HostScan, scan::ListenerQueue};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    hint::black_box,
    path::Path,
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
    }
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
    let verdict = match compare(before, after) {
        Comparison::Better => "лучше",
        Comparison::Worse => "хуже",
        Comparison::Neutral => "без заметной разницы",
        Comparison::Inconclusive => "недостаточно сопоставимых данных",
    };
    let network = compare_network(&before.network, &after.network);
    format!(
        "Синтетический однопоточный CPU-тест: {verdict} ({percent:+.1}%).\nДо: {} операций/с; после: {} операций/с.\nЭффект на TCP backlog: {network}\nОкна: overflow {:?}/{:?}; passive opens {:?}/{:?}.\nОкна короткие и не создают контролируемую нагрузку; при различии трафика или слушателей вывод неопределённый. CPU-тест не предсказывает ускорение приложения.\n",
        before.operations_per_second,
        after.operations_per_second,
        before.network.listen_overflows_delta,
        after.network.listen_overflows_delta,
        before.network.passive_opens_delta,
        after.network.passive_opens_delta
    )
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
}
