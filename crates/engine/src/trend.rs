//! A history of the server for days: a timer takes one light reading a minute (processor, memory,
//! load, the fullest disk) into a small file, kept for eight days. The window draws the last
//! hours, day or week from it. Reading only; the only things written are our own file and timer.
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const DATA: &str = "/var/lib/hosttuner/trend.csv";
const STATE: &str = "/var/lib/hosttuner/trend.state";
const SERVICE: &str = "/etc/systemd/system/tunewright-trend.service";
const TIMER: &str = "/etc/systemd/system/tunewright-trend.timer";
const KEEP_SECONDS: u64 = 8 * 24 * 3600;

/// One row of the file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Sample {
    pub time: u64,
    pub cpu: f64,
    pub mem: f64,
    pub load: f64,
    pub disk: f64,
}

#[derive(Debug, Serialize, Default)]
pub struct Status {
    pub on: bool,
    pub samples: usize,
    /// Seconds since the first sample in the file.
    pub span: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `cpu  user nice system idle iowait irq softirq steal …` → (all, idle).
pub fn cpu_counters(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let n: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    (n.len() >= 5).then(|| (n.iter().take(8).sum(), n[3] + n[4]))
}

pub fn cpu_percent(before: (u64, u64), after: (u64, u64)) -> f64 {
    let total = after.0.saturating_sub(before.0) as f64;
    let idle = after.1.saturating_sub(before.1) as f64;
    if total <= 0.0 {
        0.0
    } else {
        (100.0 * (1.0 - idle / total)).clamp(0.0, 100.0)
    }
}

fn mem_percent(meminfo: &str) -> f64 {
    let value = |name: &str| -> f64 {
        meminfo
            .lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    };
    let total = value("MemTotal:");
    if total <= 0.0 {
        0.0
    } else {
        100.0 * (1.0 - value("MemAvailable:") / total)
    }
}

/// The fullest real disk, from `df -P`.
fn disk_percent(df: &str) -> f64 {
    df.lines()
        .skip(1)
        .filter_map(|l| {
            l.split_whitespace()
                .nth(4)?
                .trim_end_matches('%')
                .parse()
                .ok()
        })
        .fold(0.0, f64::max)
}

/// The line of the file.
fn row(s: &Sample) -> String {
    format!(
        "{},{:.1},{:.1},{:.2},{:.0}\n",
        s.time, s.cpu, s.mem, s.load, s.disk
    )
}

pub fn parse(text: &str) -> Vec<Sample> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<f64> = l.split(',').filter_map(|x| x.parse().ok()).collect();
            (f.len() == 5).then(|| Sample {
                time: f[0] as u64,
                cpu: f[1],
                mem: f[2],
                load: f[3],
                disk: f[4],
            })
        })
        .collect()
}

/// The samples of the last `hours` hours as at most `buckets` averages, oldest first.
pub fn bucketed(samples: &[Sample], hours: u64, now: u64, buckets: usize) -> Vec<Sample> {
    let from = now.saturating_sub(hours * 3600);
    let step = ((hours * 3600) / buckets.max(1) as u64).max(1);
    let mut out: Vec<(u64, Vec<&Sample>)> = Vec::new();
    for s in samples.iter().filter(|s| s.time >= from) {
        let key = (s.time - from) / step;
        match out.last_mut() {
            Some((k, group)) if *k == key => group.push(s),
            _ => out.push((key, vec![s])),
        }
    }
    out.into_iter()
        .map(|(key, g)| {
            let n = g.len() as f64;
            let avg = |f: fn(&Sample) -> f64| g.iter().map(|s| f(s)).sum::<f64>() / n;
            Sample {
                time: from + key * step,
                cpu: avg(|s| s.cpu),
                mem: avg(|s| s.mem),
                load: avg(|s| s.load),
                disk: avg(|s| s.disk),
            }
        })
        .collect()
}

fn read_all() -> Vec<Sample> {
    parse(&fs::read_to_string(DATA).unwrap_or_default())
}

pub fn status() -> Status {
    let samples = read_all();
    Status {
        on: Path::new(TIMER).exists(),
        samples: samples.len(),
        span: samples.first().map_or(0, |f| now().saturating_sub(f.time)),
    }
}

pub fn read(hours: u64) -> Vec<Sample> {
    bucketed(&read_all(), hours.clamp(1, 168), now(), 240)
}

/// One reading, appended; the file is cut to eight days when it is rewritten.
pub fn sample() -> Result<String> {
    let stat = fs::read_to_string("/proc/stat").unwrap_or_default();
    let counters = cpu_counters(&stat).context("no processor counters")?;
    let before = fs::read_to_string(STATE).ok().and_then(|t| {
        let mut w = t.split_whitespace().filter_map(|x| x.parse::<u64>().ok());
        Some((w.next()?, w.next()?))
    });
    fs::create_dir_all("/var/lib/hosttuner")?;
    fs::write(STATE, format!("{} {}\n", counters.0, counters.1))?;
    let Some(before) = before else {
        return Ok("First reading kept; the next one makes a sample.".into());
    };
    let df = Command::new("df")
        .args([
            "-P", "-x", "tmpfs", "-x", "devtmpfs", "-x", "squashfs", "-x", "overlay",
        ])
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let load = fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse().ok())
        .unwrap_or(0.0);
    let s = Sample {
        time: now(),
        cpu: cpu_percent(before, counters),
        mem: mem_percent(&fs::read_to_string("/proc/meminfo").unwrap_or_default()),
        load,
        disk: disk_percent(&df),
    };
    let mut all = read_all();
    all.retain(|x| x.time + KEEP_SECONDS >= s.time);
    all.push(s);
    // A rewrite once an hour; otherwise one line is added.
    if s.time % 3600 < 60 || all.len() < 2 {
        fs::write(DATA, all.iter().map(row).collect::<String>())?;
    } else {
        use std::io::Write;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(DATA)?
            .write_all(row(&s).as_bytes())?;
    }
    Ok(format!(
        "cpu {:.0}% memory {:.0}% load {:.2}",
        s.cpu, s.mem, s.load
    ))
}

fn systemctl(args: &[&str]) -> Result<()> {
    let status = Command::new("systemctl").args(args).status()?;
    anyhow::ensure!(status.success(), "systemctl {} failed", args.join(" "));
    Ok(())
}

pub fn enable() -> Result<String> {
    crate::tui::ensure_root()?;
    let binary = std::env::current_exe()?;
    let installed = Path::new("/usr/local/bin/ht");
    if binary != installed {
        let next = installed.with_extension("new");
        let _ = fs::remove_file(&next);
        fs::copy(&binary, &next)?;
        fs::rename(&next, installed)?;
    }
    fs::create_dir_all("/var/lib/hosttuner")?;
    fs::write(
        SERVICE,
        format!(
            "[Unit]\nDescription=HostTuner history (one light reading)\n\n[Service]\nType=oneshot\nExecStart=/usr/local/bin/ht trend sample\nNice=15\n{}{}",
            crate::monitor::HARDEN_LIGHT,
            crate::monitor::HARDEN_STRICT
        ),
    )?;
    fs::write(
        TIMER,
        "[Unit]\nDescription=HostTuner history every minute\n\n[Timer]\nOnBootSec=1min\nOnUnitActiveSec=1min\nAccuracySec=5s\n\n[Install]\nWantedBy=timers.target\n",
    )?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", "tunewright-trend.timer"])?;
    Ok("The history is on: one light reading a minute, kept for eight days.".into())
}

pub fn disable() -> Result<String> {
    crate::tui::ensure_root()?;
    if !Path::new(TIMER).exists() {
        return Ok("The history was already off.".into());
    }
    systemctl(&["disable", "--now", "tunewright-trend.timer"])?;
    fs::remove_file(SERVICE)?;
    fs::remove_file(TIMER)?;
    systemctl(&["daemon-reload"])?;
    Ok("The history is off. What was collected stays in the file.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_and_shares() {
        let stat = "cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 1 2 3 4 5\n";
        assert_eq!(cpu_counters(stat), Some((1000, 800)));
        assert_eq!(cpu_percent((1000, 800), (2000, 1300)), 50.0);
        assert_eq!(cpu_percent((5, 5), (5, 5)), 0.0);
        let mem = "MemTotal: 1000 kB\nMemAvailable: 250 kB\n";
        assert_eq!(mem_percent(mem), 75.0);
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/a 1 1 1 42% /\n/dev/b 1 1 1 91% /data\n";
        assert_eq!(disk_percent(df), 91.0);
    }

    #[test]
    fn the_file_round_trips_and_is_averaged() {
        let s = |t, cpu| Sample {
            time: t,
            cpu,
            mem: 50.0,
            load: 1.0,
            disk: 10.0,
        };
        let text: String = [s(1000, 10.0), s(1060, 30.0), s(5000, 60.0)]
            .iter()
            .map(row)
            .collect();
        let back = parse(&text);
        assert_eq!(back.len(), 3);
        assert_eq!(back[1].cpu, 30.0);
        assert!(parse("junk\n1,2\n").is_empty());
        // Two hours, four buckets of half an hour: the first two samples share one.
        let b = bucketed(&back, 2, 6000, 4);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].cpu, 20.0);
        assert_eq!(b[1].cpu, 60.0);
        // Nothing older than the window.
        assert!(bucketed(&back, 1, 100_000, 4).is_empty());
    }
}
