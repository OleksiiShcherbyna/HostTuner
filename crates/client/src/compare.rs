//! Two servers side by side: what the last check of each says, line by line, differences first.
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: &'static str,
    pub left: String,
    pub right: String,
}

impl Row {
    pub fn same(&self) -> bool {
        self.left == self.right
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::Null => "—".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn set(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The names that stand on one side only, as `only here: a, b`.
fn only(mine: &BTreeSet<String>, other: &BTreeSet<String>) -> String {
    let list: Vec<&str> = mine.difference(other).map(String::as_str).collect();
    if list.is_empty() {
        "—".into()
    } else {
        list.join(", ")
    }
}

/// `a` and `b` are the results of the overview of two servers.
pub fn compare(a: &Value, b: &Value) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut scalar = |label: &'static str, left: &Value, right: &Value| {
        rows.push(Row {
            label,
            left: text(left),
            right: text(right),
        });
    };
    let (sa, sb) = (&a["scan"], &b["scan"]);
    scalar("os", &sa["os"], &sb["os"]);
    scalar("kernel", &sa["kernel"], &sb["kernel"]);
    scalar("arch", &sa["architecture"], &sb["architecture"]);
    scalar("cpus", &sa["cpu_count"], &sb["cpu_count"]);
    scalar("memory", &sa["memory_total_kib"], &sb["memory_total_kib"]);
    scalar("firewall", &sa["firewall"], &sb["firewall"]);
    scalar("score", &a["score"], &b["score"]);
    scalar(
        "updates",
        &a["updates"]
            .as_array()
            .map_or(Value::Null, |u| u.len().into()),
        &b["updates"]
            .as_array()
            .map_or(Value::Null, |u| u.len().into()),
    );
    // Sets: what runs or listens on one server and not on the other.
    for (label, key) in [("services", "services"), ("ports", "listening_ports")] {
        let (x, y) = (set(&sa[key]), set(&sb[key]));
        rows.push(Row {
            label,
            left: only(&x, &y),
            right: only(&y, &x),
        });
    }
    let (fa, fb) = (set(&a["failed"]), set(&b["failed"]));
    rows.push(Row {
        label: "failed",
        left: if fa.is_empty() {
            "—".into()
        } else {
            fa.into_iter().collect::<Vec<_>>().join(", ")
        },
        right: if fb.is_empty() {
            "—".into()
        } else {
            fb.into_iter().collect::<Vec<_>>().join(", ")
        },
    });
    // Kernel settings that differ.
    let (ka, kb) = (
        sa["sysctls"].as_object().cloned().unwrap_or_default(),
        sb["sysctls"].as_object().cloned().unwrap_or_default(),
    );
    let keys: BTreeSet<&String> = ka.keys().chain(kb.keys()).collect();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for key in keys {
        let (x, y) = (ka.get(key).map(text), kb.get(key).map(text));
        if x != y {
            left.push(format!("{key}={}", x.unwrap_or_else(|| "—".into())));
            right.push(format!("{key}={}", y.unwrap_or_else(|| "—".into())));
        }
    }
    rows.push(Row {
        label: "sysctl",
        left: if left.is_empty() {
            "—".into()
        } else {
            left.join("\n")
        },
        right: if right.is_empty() {
            "—".into()
        } else {
            right.join("\n")
        },
    });
    // Differences first, in the order found.
    let (mut diff, same): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|r| !r.same());
    diff.extend(same);
    diff
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn differences_come_first() {
        let a = json!({"scan": {"os": "Ubuntu 24.04", "kernel": "6.8", "services": ["nginx", "ssh"],
            "sysctls": {"vm.swappiness": "60"}}, "score": 80, "updates": [1, 2]});
        let b = json!({"scan": {"os": "Ubuntu 24.04", "kernel": "6.8", "services": ["ssh", "redis"],
            "sysctls": {"vm.swappiness": "10"}}, "score": 90, "updates": []});
        let rows = compare(&a, &b);
        let first_same = rows.iter().position(Row::same).unwrap();
        assert!(rows[..first_same].iter().all(|r| !r.same()));
        let services = rows.iter().find(|r| r.label == "services").unwrap();
        assert_eq!(
            (services.left.as_str(), services.right.as_str()),
            ("nginx", "redis")
        );
        let sysctl = rows.iter().find(|r| r.label == "sysctl").unwrap();
        assert_eq!(sysctl.left, "vm.swappiness=60");
        assert!(rows.iter().find(|r| r.label == "os").unwrap().same());
    }
}
