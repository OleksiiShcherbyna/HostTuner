//! Health of each physical disk from `smartctl -j`: the verdict, the temperature, the hours it
//! has run, how worn an SSD is, and the counters that come before a failure (sectors that were
//! moved or cannot be read, media errors). Reading only.
use serde::Serialize;
use serde_json::Value;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Disk {
    pub device: String,
    pub model: String,
    pub bytes: u64,
    /// The disk's own verdict. `None` when it gives none (a virtual disk).
    pub passed: Option<bool>,
    pub celsius: Option<f64>,
    pub power_on_hours: Option<u64>,
    /// How much of an SSD's rated life is used, in percent.
    pub wear_percent: Option<u64>,
    /// Plain words about what is wrong, empty when nothing is.
    pub warnings: Vec<String>,
}

/// One disk from the JSON of `smartctl -j -a`.
pub fn parse(device: &str, json: &Value) -> Option<Disk> {
    // Without a model there was no answer from the disk at all.
    let model = json["model_name"]
        .as_str()
        .or_else(|| json["model_family"].as_str())?;
    let mut d = Disk {
        device: device.to_owned(),
        model: model.to_owned(),
        bytes: json["user_capacity"]["bytes"].as_u64().unwrap_or(0),
        passed: json["smart_status"]["passed"].as_bool(),
        celsius: json["temperature"]["current"].as_f64(),
        power_on_hours: json["power_on_time"]["hours"].as_u64(),
        ..Disk::default()
    };
    if d.passed == Some(false) {
        d.warnings
            .push("The disk says it is failing: copy the data off now".into());
    }
    // NVMe keeps its own log.
    let n = &json["nvme_smart_health_information_log"];
    if n.is_object() {
        d.wear_percent = n["percentage_used"].as_u64();
        if n["critical_warning"].as_u64().unwrap_or(0) > 0 {
            d.warnings.push("The disk raised a critical warning".into());
        }
        if n["media_errors"].as_u64().unwrap_or(0) > 0 {
            d.warnings
                .push(format!("{} media errors", n["media_errors"]));
        }
        if let (Some(s), Some(t)) = (
            n["available_spare"].as_u64(),
            n["available_spare_threshold"].as_u64(),
        ) && s <= t
        {
            d.warnings.push("Spare area is used up".into());
        }
    }
    // SATA keeps numbered attributes; the raw value of these is a count of trouble.
    if let Some(table) = json["ata_smart_attributes"]["table"].as_array() {
        for a in table {
            let raw = a["raw"]["value"].as_u64().unwrap_or(0);
            match a["id"].as_u64() {
                Some(5) if raw > 0 => d
                    .warnings
                    .push(format!("{raw} sectors were moved to spare (reallocated)")),
                Some(197) if raw > 0 => d
                    .warnings
                    .push(format!("{raw} sectors wait to be moved (pending)")),
                Some(198) if raw > 0 => d
                    .warnings
                    .push(format!("{raw} sectors cannot be read (uncorrectable)")),
                Some(177 | 231 | 233) if d.wear_percent.is_none() => {
                    // These count down from 100: the value is what is left.
                    if let Some(v) = a["value"].as_u64() {
                        d.wear_percent = Some(100u64.saturating_sub(v));
                    }
                }
                _ => {}
            }
        }
    }
    if d.wear_percent.is_some_and(|w| w >= 90) {
        d.warnings
            .push("Nearly all of the rated writes are used".into());
    }
    if d.celsius.is_some_and(|t| t >= 60.0) {
        d.warnings.push("The disk is hot".into());
    }
    Some(d)
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Report {
    pub installed: bool,
    pub disks: Vec<Disk>,
}

fn out(program: &str, args: &[&str]) -> Option<String> {
    // smartctl uses bits of its exit code for findings; the JSON is there regardless.
    let o = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

pub fn report() -> Report {
    let Some(scan) = out("smartctl", &["--scan", "-j"]) else {
        return Report::default();
    };
    let mut r = Report {
        installed: true,
        disks: Vec::new(),
    };
    let scan: Value = serde_json::from_str(&scan).unwrap_or_default();
    for dev in scan["devices"].as_array().into_iter().flatten() {
        let Some(name) = dev["name"].as_str() else {
            continue;
        };
        let Some(text) = out("smartctl", &["-j", "-a", name]) else {
            continue;
        };
        if let Ok(json) = serde_json::from_str::<Value>(&text)
            && let Some(d) = parse(name, &json)
        {
            r.disks.push(d);
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_healthy_nvme() {
        let d = parse(
            "/dev/nvme0",
            &json!({"model_name":"Samsung SSD 980","user_capacity":{"bytes":500107862016u64},
              "smart_status":{"passed":true},"temperature":{"current":41},"power_on_time":{"hours":1200},
              "nvme_smart_health_information_log":{"percentage_used":3,"critical_warning":0,"media_errors":0,
                "available_spare":100,"available_spare_threshold":10}}),
        )
        .unwrap();
        assert_eq!(d.passed, Some(true));
        assert_eq!(d.wear_percent, Some(3));
        assert!(d.warnings.is_empty());
    }

    #[test]
    fn a_sata_disk_that_starts_to_fail() {
        let d = parse(
            "/dev/sda",
            &json!({"model_name":"ST4000DM004","smart_status":{"passed":true},"temperature":{"current":63},
              "ata_smart_attributes":{"table":[
                {"id":5,"value":90,"raw":{"value":12}},
                {"id":197,"value":100,"raw":{"value":3}},
                {"id":9,"value":80,"raw":{"value":30000}}]}}),
        )
        .unwrap();
        // Still passing its own test, and already telling the person three things.
        assert_eq!(d.passed, Some(true));
        assert_eq!(d.warnings.len(), 3, "{:?}", d.warnings);
    }

    #[test]
    fn an_ssd_counts_wear_down_from_a_hundred() {
        let d = parse(
            "/dev/sdb",
            &json!({"model_name":"Crucial","ata_smart_attributes":{"table":[{"id":177,"value":6,"raw":{"value":0}}]}}),
        )
        .unwrap();
        assert_eq!(d.wear_percent, Some(94));
        assert!(!d.warnings.is_empty());
    }

    #[test]
    fn no_answer_is_no_disk() {
        assert!(parse("/dev/sdc", &json!({"smartctl":{"exit_status":2}})).is_none());
    }
}
