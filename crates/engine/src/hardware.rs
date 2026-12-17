//! What the machine feels like, beyond CPU and memory: temperatures and fans from the kernel,
//! video cards through `nvidia-smi` when it is there, and what each running container takes of
//! the processor and memory. Reading only.
use serde::Serialize;
use std::{fs, path::Path, process::Command};

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Temperature {
    /// The chip or zone: `coretemp`, `nvme`, `acpitz`.
    pub chip: String,
    /// The sensor on it: `Package id 0`, `Composite`, `temp1`.
    pub label: String,
    pub celsius: f64,
    /// Where the maker says it gets too hot, when it says.
    pub limit: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Fan {
    pub chip: String,
    pub label: String,
    pub rpm: u64,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub celsius: Option<f64>,
    pub load: Option<f64>,
    pub memory_used_mib: Option<u64>,
    pub memory_total_mib: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Usage {
    pub name: String,
    pub cpu: f64,
    pub memory_bytes: u64,
    pub memory_limit_bytes: u64,
    pub memory_percent: f64,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Report {
    pub temperatures: Vec<Temperature>,
    pub fans: Vec<Fan>,
    pub gpus: Vec<Gpu>,
    pub containers: Vec<Usage>,
    /// Docker is installed but its answer was not readable.
    pub note: String,
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|t| t.trim().to_owned())
}

fn milli(path: &Path) -> Option<f64> {
    read(path)?.parse::<f64>().ok().map(|v| v / 1000.0)
}

/// Sensors of one `hwmon` directory (or the same layout elsewhere).
pub fn read_hwmon(dir: &Path) -> (Vec<Temperature>, Vec<Fan>) {
    let chip = read(&dir.join("name")).unwrap_or_else(|| {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let (mut temps, mut fans) = (Vec::new(), Vec::new());
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in &names {
        if let Some(n) = name
            .strip_prefix("temp")
            .and_then(|r| r.strip_suffix("_input"))
        {
            let Some(celsius) = milli(&dir.join(name)) else {
                continue;
            };
            // 0 and absurd values are sensors that are not wired.
            if !(1.0..=150.0).contains(&celsius) {
                continue;
            }
            let limit = milli(&dir.join(format!("temp{n}_crit")))
                .or_else(|| milli(&dir.join(format!("temp{n}_max"))))
                .filter(|l| *l > 0.0 && *l < 200.0);
            temps.push(Temperature {
                chip: chip.clone(),
                label: read(&dir.join(format!("temp{n}_label")))
                    .unwrap_or_else(|| format!("temp{n}")),
                celsius,
                limit,
            });
        } else if let Some(n) = name
            .strip_prefix("fan")
            .and_then(|r| r.strip_suffix("_input"))
        {
            let Some(rpm) = read(&dir.join(name)).and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            fans.push(Fan {
                chip: chip.clone(),
                label: read(&dir.join(format!("fan{n}_label")))
                    .unwrap_or_else(|| format!("fan{n}")),
                rpm,
            });
        }
    }
    (temps, fans)
}

/// `name, temp, load %, used MiB, total MiB` lines of `nvidia-smi --format=csv,noheader,nounits`.
pub fn parse_nvidia(text: &str) -> Vec<Gpu> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            if f.len() < 5 || f[0].is_empty() {
                return None;
            }
            Some(Gpu {
                name: f[0].to_owned(),
                celsius: f[1].parse().ok(),
                load: f[2].parse().ok(),
                memory_used_mib: f[3].parse().ok(),
                memory_total_mib: f[4].parse().ok(),
            })
        })
        .collect()
}

/// `12.5MiB`, `1.2GiB`, `300kB`, `0B` to bytes.
pub fn parse_size(text: &str) -> u64 {
    let t = text.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let Ok(n) = t[..split].parse::<f64>() else {
        return 0;
    };
    let unit = match t[split..].trim().to_ascii_lowercase().as_str() {
        "b" | "" => 1.0,
        "kb" => 1e3,
        "kib" => 1024.0,
        "mb" => 1e6,
        "mib" => 1024.0 * 1024.0,
        "gb" => 1e9,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "tb" => 1e12,
        "tib" => 1024f64.powi(4),
        _ => return 0,
    };
    (n * unit) as u64
}

/// `name|12.50%|40MiB / 1.9GiB|2.10%` lines of `docker stats --no-stream`.
pub fn parse_docker_stats(text: &str) -> Vec<Usage> {
    let mut out: Vec<Usage> = text
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            if f.len() < 4 {
                return None;
            }
            let (used, limit) = f[2].split_once('/')?;
            Some(Usage {
                name: f[0].trim().to_owned(),
                cpu: f[1].trim().trim_end_matches('%').parse().unwrap_or(0.0),
                memory_bytes: parse_size(used),
                memory_limit_bytes: parse_size(limit),
                memory_percent: f[3].trim().trim_end_matches('%').parse().unwrap_or(0.0),
            })
        })
        .collect();
    out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.name.cmp(&b.name)));
    out
}

fn out(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

pub fn report() -> Report {
    let mut r = Report::default();
    for entry in fs::read_dir("/sys/class/hwmon")
        .into_iter()
        .flatten()
        .flatten()
    {
        let (t, f) = read_hwmon(&entry.path());
        r.temperatures.extend(t);
        r.fans.extend(f);
    }
    // Machines without hwmon (many VMs and ARM boards) still have thermal zones.
    if r.temperatures.is_empty() {
        for entry in fs::read_dir("/sys/class/thermal")
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if !entry
                .file_name()
                .to_string_lossy()
                .starts_with("thermal_zone")
            {
                continue;
            }
            if let Some(celsius) = milli(&path.join("temp")).filter(|c| (1.0..=150.0).contains(c)) {
                r.temperatures.push(Temperature {
                    chip: read(&path.join("type")).unwrap_or_else(|| "thermal".into()),
                    label: entry.file_name().to_string_lossy().into_owned(),
                    celsius,
                    limit: None,
                });
            }
        }
    }
    r.temperatures
        .sort_by(|a, b| b.celsius.total_cmp(&a.celsius));
    if let Some(text) = out(
        "nvidia-smi",
        &[
            "--query-gpu=name,temperature.gpu,utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ],
    ) {
        r.gpus = parse_nvidia(&text);
    }
    if out("docker", &["--version"]).is_some() {
        match out(
            "docker",
            &[
                "stats",
                "--no-stream",
                "--format",
                "{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}|{{.MemPerc}}",
            ],
        ) {
            Some(text) => r.containers = parse_docker_stats(&text),
            None => r.note = "docker did not answer".into(),
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_in_both_unit_systems() {
        assert_eq!(parse_size("40MiB"), 40 * 1024 * 1024);
        assert_eq!(parse_size("1.5GiB"), 1610612736);
        assert_eq!(parse_size("300kB"), 300_000);
        assert_eq!(parse_size("0B"), 0);
        assert_eq!(parse_size("junk"), 0);
    }

    #[test]
    fn docker_stats_sorted_by_cpu() {
        let u = parse_docker_stats(
            "web|1.50%|40MiB / 1.9GiB|2.05%\ndb|12.00%|300MiB / 1.9GiB|15.40%\nbroken line\n",
        );
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].name, "db");
        assert_eq!(u[0].memory_bytes, 300 * 1024 * 1024);
        assert!((u[1].memory_percent - 2.05).abs() < 1e-9);
    }

    #[test]
    fn a_real_docker_line() {
        let u = parse_docker_stats("greenops-dev-web-1|0.00%|87.94MiB / 15.62GiB|0.55%\n");
        assert_eq!(u[0].name, "greenops-dev-web-1");
        assert!(u[0].memory_limit_bytes > 16_000_000_000);
    }

    #[test]
    fn video_card_line() {
        let g = parse_nvidia("NVIDIA GeForce RTX 3080, 54, 12, 1024, 10240\n");
        assert_eq!(g[0].name, "NVIDIA GeForce RTX 3080");
        assert_eq!(g[0].celsius, Some(54.0));
        assert_eq!(g[0].memory_total_mib, Some(10240));
        assert!(parse_nvidia("No devices were found\n").is_empty());
    }

    #[test]
    fn hwmon_directory_with_limit_and_unwired_sensor() {
        let dir = std::env::temp_dir().join(format!("tw-hwmon-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (f, v) in [
            ("name", "coretemp"),
            ("temp1_input", "61000"),
            ("temp1_label", "Package id 0"),
            ("temp1_crit", "100000"),
            ("temp2_input", "0"),
            ("fan1_input", "1800"),
        ] {
            fs::write(dir.join(f), v).unwrap();
        }
        let (t, f) = read_hwmon(&dir);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].label, "Package id 0");
        assert_eq!(t[0].limit, Some(100.0));
        assert_eq!(f[0].rpm, 1800);
    }
}
