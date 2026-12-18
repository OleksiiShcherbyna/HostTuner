//! What the window remembers about a server between checks: a short history of the score and the
//! counts (for the trend), what is worth a notification when a check finds it, and the person's
//! choice of how often to check in the background.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

const KEEP: usize = 400;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub t: u64,
    pub score: Option<i64>,
    pub updates: Option<u64>,
    pub security: Option<u64>,
    pub problems: u32,
    pub warnings: u32,
}

pub fn snapshot(overview: &Value, t: u64) -> Snapshot {
    let count = |level: &str| {
        overview["audit"].as_array().map_or(0, |a| {
            a.iter().filter(|x| x["severity"] == level).count() as u32
        })
    };
    Snapshot {
        t,
        score: overview["score"].as_i64(),
        updates: overview["update_count"]
            .as_u64()
            .or_else(|| overview["updates"].as_array().map(|a| a.len() as u64)),
        security: overview["security_count"].as_u64(),
        problems: count("problem"),
        warnings: count("warn"),
    }
}

fn read_all(dir: &Path) -> serde_json::Map<String, Value> {
    std::fs::read(dir.join("history.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Adds one point to a server's history. Failing to write is not worth an error to the person.
pub fn record(dir: &Path, server: u64, snap: &Snapshot) {
    let mut all = read_all(dir);
    let list = all.entry(server.to_string()).or_insert_with(|| json!([]));
    if let Some(a) = list.as_array_mut() {
        a.push(json!(snap));
        let extra = a.len().saturating_sub(KEEP);
        a.drain(..extra);
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join("history.json"), Value::Object(all).to_string());
}

pub fn series(dir: &Path, server: u64) -> Vec<Snapshot> {
    read_all(dir)
        .get(&server.to_string())
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// Something a check found that is worth telling the person about, in words the window turns
/// into the person's language.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Alert {
    /// `score`, `problems`, `cert`, `reboot`, `failed`.
    pub kind: &'static str,
    pub a: i64,
    pub b: i64,
    pub name: String,
}

const SOON: i64 = 14;

/// What changed for the worse between two checks. The first check of a server tells nothing:
/// there is nothing to compare with.
pub fn alerts(before: Option<&Value>, now: &Value) -> Vec<Alert> {
    let Some(before) = before else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let (Some(a), Some(b)) = (before["score"].as_i64(), now["score"].as_i64())
        && b <= a - 5
    {
        out.push(Alert {
            kind: "score",
            a,
            b,
            name: String::new(),
        });
    }
    let (p0, p1) = (snapshot(before, 0).problems, snapshot(now, 0).problems);
    if p1 > p0 {
        out.push(Alert {
            kind: "problems",
            a: p0 as i64,
            b: p1 as i64,
            name: String::new(),
        });
    }
    if now["reboot_required"] == true && before["reboot_required"] != true {
        out.push(Alert {
            kind: "reboot",
            a: 0,
            b: 1,
            name: String::new(),
        });
    }
    // A service or container that was fine at the check before.
    if let Some(earlier) = before["failed"].as_array() {
        for name in now["failed"].as_array().into_iter().flatten() {
            if !earlier.contains(name) {
                out.push(Alert {
                    kind: "failed",
                    a: 0,
                    b: 1,
                    name: name.as_str().unwrap_or_default().to_owned(),
                });
            }
        }
    }
    let days = |v: &Value, name: &str| {
        v["certs"].as_array()?.iter().find(|c| c["name"] == name)?["days_left"].as_i64()
    };
    for c in now["certs"].as_array().into_iter().flatten() {
        let name = c["name"].as_str().unwrap_or_default();
        let left = c["days_left"].as_i64().unwrap_or(i64::MAX);
        // Only when it crosses the line, so the same warning does not come at every check.
        if left <= SOON && days(before, name).is_none_or(|d| d > SOON) {
            out.push(Alert {
                kind: "cert",
                a: left,
                b: SOON,
                name: name.to_owned(),
            });
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Prefs {
    /// 0 is off.
    pub notify_minutes: u32,
    /// Width of the server list in points; 0 is the usual one.
    #[serde(default)]
    pub sidebar_width: u32,
    /// 1 Russian, 2 English; 0 follows the system.
    #[serde(default)]
    pub language: u8,
    /// Size of the text in points; 0 is the usual one.
    #[serde(default)]
    pub text_size: u32,
    /// The theme's id and the two font families; empty means the usual one.
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub font: String,
    #[serde(default)]
    pub code_font: String,
    #[serde(default)]
    pub code_size: u32,
    /// Look for a newer version only when asked.
    #[serde(default)]
    pub manual_updates: bool,
    /// Do not read every tab of a server when it is first opened.
    #[serde(default)]
    pub no_preload: bool,
    /// Commands kept for the terminal.
    #[serde(default)]
    pub snippets: Vec<String>,
    /// The rail of tabs is open, with the names beside the icons.
    #[serde(default)]
    pub nav_open: bool,
    /// SSH tunnels the person keeps.
    #[serde(default)]
    pub tunnels: Vec<crate::tunnels::Saved>,
    /// Open the server that was open when the program was closed.
    #[serde(default)]
    pub reopen_last: bool,
    #[serde(default)]
    pub last_server: u64,
    /// Seconds between readings on Monitoring; 0 is the usual 3.
    #[serde(default)]
    pub monitor_every: u32,
    /// The dots on the network picture stand still.
    #[serde(default)]
    pub still_map: bool,
    /// Seconds to wait for a server, and between "are you there" questions; 0 is the usual 15.
    #[serde(default)]
    pub ssh_timeout: u32,
    #[serde(default)]
    pub ssh_alive: u32,
    /// A system notification is not shown, only the mark in the window.
    #[serde(default)]
    pub quiet_notices: bool,
}

pub const CHOICES: [u32; 4] = [0, 15, 60, 360];

impl Prefs {
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join("prefs.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|p: &Prefs| CHOICES.contains(&p.notify_minutes))
            .unwrap_or_default()
    }
    pub fn save(&self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(dir.join("prefs.json"), json!(self).to_string());
    }
    /// The next choice in the cycle off → 15 min → 1 h → 6 h → off.
    pub fn next(self) -> Self {
        let i = CHOICES
            .iter()
            .position(|c| *c == self.notify_minutes)
            .unwrap_or(0);
        Self {
            notify_minutes: CHOICES[(i + 1) % CHOICES.len()],
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(score: i64, problems: usize, reboot: bool, cert_days: i64) -> Value {
        json!({
            "score": score,
            "audit": (0..problems).map(|_| json!({"severity":"problem"})).collect::<Vec<_>>(),
            "reboot_required": reboot,
            "certs": [{"name":"a.example","days_left":cert_days}],
        })
    }

    #[test]
    fn only_a_change_for_the_worse_is_worth_a_notification() {
        let calm = check(90, 0, false, 60);
        assert!(alerts(None, &calm).is_empty());
        assert!(alerts(Some(&calm), &check(88, 0, false, 59)).is_empty());
        let kinds = |now: Value| -> Vec<&'static str> {
            alerts(Some(&calm), &now).iter().map(|a| a.kind).collect()
        };
        assert_eq!(kinds(check(80, 0, false, 60)), ["score"]);
        assert_eq!(kinds(check(90, 2, false, 60)), ["problems"]);
        assert_eq!(kinds(check(90, 0, true, 60)), ["reboot"]);
        assert_eq!(kinds(check(90, 0, false, 10)), ["cert"]);
        // Already soon last time: the same cert does not ring again.
        assert!(alerts(Some(&check(90, 0, false, 10)), &check(90, 0, false, 9)).is_empty());
        // Better is never an alert.
        assert!(alerts(Some(&check(60, 3, true, 5)), &check(95, 0, false, 80)).is_empty());
    }

    #[test]
    fn history_keeps_the_last_points_per_server() {
        let dir = std::env::temp_dir().join(format!("tw-watch-{}", crate::random_hex(4)));
        for i in 0..(KEEP as u64 + 5) {
            record(&dir, 7, &snapshot(&check(80, 1, false, 30), i));
        }
        record(&dir, 8, &snapshot(&check(50, 0, false, 30), 1));
        let s = series(&dir, 7);
        assert_eq!(s.len(), KEEP);
        assert_eq!(s.last().map(|p| p.t), Some(KEEP as u64 + 4));
        assert_eq!((s[0].score, s[0].problems), (Some(80), 1));
        assert_eq!(series(&dir, 8).len(), 1);
        assert!(series(&dir, 9).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_choice_of_how_often_goes_round() {
        let mut p = Prefs::default();
        let mut seen = vec![p.notify_minutes];
        for _ in 0..4 {
            p = p.next();
            seen.push(p.notify_minutes);
        }
        assert_eq!(seen, [0, 15, 60, 360, 0]);
    }
}
