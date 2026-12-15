//! The monitoring tab: the client reads the server's counters every three seconds while the tab is
//! open and draws the difference as graphs. Nothing is installed on the server and nothing is kept
//! on it; the graphs start when the tab is opened and hold the last ten minutes.
use serde_json::Value;
use std::collections::VecDeque;

pub const KEEP: usize = 200;
/// Seconds between two readings.
pub const EVERY: u64 = 3;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Point {
    pub cpu: f64,
    pub mem: f64,
    pub load: f64,
    pub rx: f64,
    pub tx: f64,
    pub read: f64,
    pub write: f64,
    pub conns: f64,
}

#[derive(Clone, Copy)]
struct Raw {
    uptime: f64,
    cpu_total: u64,
    cpu_idle: u64,
    rx: u64,
    tx: u64,
    read: u64,
    write: u64,
}

#[derive(Default)]
pub struct Series {
    raw: Option<Raw>,
    pub points: VecDeque<Point>,
    /// The last reading as it came: memory sizes, load, disks.
    pub latest: Value,
}

impl Series {
    pub fn push(&mut self, v: &Value) {
        let n = |x: &Value| x.as_u64().unwrap_or(0);
        let raw = Raw {
            uptime: v["uptime"].as_f64().unwrap_or(0.0),
            cpu_total: n(&v["cpu"]["total"]),
            cpu_idle: n(&v["cpu"]["idle"]),
            rx: n(&v["net"]["read"]),
            tx: n(&v["net"]["write"]),
            read: n(&v["disk"]["read"]),
            write: n(&v["disk"]["write"]),
        };
        let total = v["memory"]["total_kib"].as_f64().unwrap_or(0.0);
        let free = v["memory"]["available_kib"].as_f64().unwrap_or(0.0);
        if let Some(prev) = self.raw {
            let dt = raw.uptime - prev.uptime;
            if dt < 0.0 || raw.cpu_total < prev.cpu_total {
                // The server restarted: the counters began again.
                self.points.clear();
            } else if dt > 0.2 {
                let dtotal = (raw.cpu_total - prev.cpu_total) as f64;
                let didle = raw.cpu_idle.saturating_sub(prev.cpu_idle) as f64;
                let rate = |a: u64, b: u64| a.saturating_sub(b) as f64 / dt;
                self.points.push_back(Point {
                    cpu: if dtotal > 0.0 {
                        (100.0 * (1.0 - didle / dtotal)).clamp(0.0, 100.0)
                    } else {
                        0.0
                    },
                    mem: if total > 0.0 {
                        (100.0 * (1.0 - free / total)).clamp(0.0, 100.0)
                    } else {
                        0.0
                    },
                    load: v["load"][0].as_f64().unwrap_or(0.0),
                    rx: rate(raw.rx, prev.rx),
                    tx: rate(raw.tx, prev.tx),
                    read: rate(raw.read, prev.read),
                    write: rate(raw.write, prev.write),
                    conns: v["tcp_established"].as_f64().unwrap_or(0.0),
                });
                while self.points.len() > KEEP {
                    self.points.pop_front();
                }
            }
        }
        self.raw = Some(raw);
        self.latest = v.clone();
    }
}

/// 1536 → "1.5 KB/s".
pub fn rate(bytes: f64) -> String {
    let units = ["B/s", "KB/s", "MB/s", "GB/s"];
    let mut v = bytes.max(0.0);
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reading(up: f64, total: u64, idle: u64, rx: u64) -> Value {
        json!({
            "uptime": up,
            "cpu": {"total": total, "idle": idle},
            "memory": {"total_kib": 1000, "available_kib": 250},
            "load": [0.5, 0.4, 0.3],
            "net": {"read": rx, "write": 0},
            "disk": {"read": 0, "write": 0},
            "tcp_established": 7,
        })
    }

    #[test]
    fn the_first_reading_only_sets_the_start_and_later_ones_give_rates() {
        let mut s = Series::default();
        s.push(&reading(100.0, 1000, 800, 0));
        assert!(s.points.is_empty());
        s.push(&reading(102.0, 1200, 900, 4096));
        let p = s.points[0];
        // 200 ticks passed, 100 of them idle.
        assert_eq!(p.cpu, 50.0);
        assert_eq!(p.mem, 75.0);
        assert_eq!(p.rx, 2048.0);
        assert_eq!(p.conns, 7.0);
    }

    #[test]
    fn a_restart_of_the_server_starts_the_graphs_again() {
        let mut s = Series::default();
        s.push(&reading(100.0, 1000, 800, 0));
        s.push(&reading(102.0, 1200, 900, 10));
        assert_eq!(s.points.len(), 1);
        s.push(&reading(5.0, 40, 30, 0));
        assert!(s.points.is_empty());
    }

    #[test]
    fn rates_are_written_in_the_unit_that_fits() {
        assert_eq!(rate(12.0), "12 B/s");
        assert_eq!(rate(1536.0), "1.5 KB/s");
        assert_eq!(rate(5.0 * 1024.0 * 1024.0), "5.0 MB/s");
    }

    #[test]
    fn only_the_last_readings_are_kept() {
        let mut s = Series::default();
        for i in 0..(KEEP as u64 + 50) {
            s.push(&reading(i as f64 * 2.0, i * 100, i * 50, 0));
        }
        assert_eq!(s.points.len(), KEEP);
    }
}
