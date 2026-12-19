//! Netplan, read only: which files describe the network of this server and what they say.
//! Nothing is changed here: a wrong network setting can cut the server off, and a safe change
//! needs a way back that a test machine with one network card cannot prove.
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize, PartialEq)]
pub struct File {
    pub path: String,
    pub text: String,
    /// Network cards named in `ethernets`, `bonds`, `bridges`, `vlans`, `wifis`.
    pub interfaces: Vec<String>,
    pub dhcp4: bool,
    pub static_addresses: Vec<String>,
    pub nameservers: Vec<String>,
}

fn clean(value: &str) -> String {
    value
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_owned()
}

/// A summary of one file, by its lines: netplan is a small, regular YAML.
pub fn summarize(path: &str, text: &str) -> File {
    let mut interfaces = Vec::new();
    let mut dhcp4 = false;
    let mut static_addresses = Vec::new();
    let mut nameservers = Vec::new();
    let mut section = "";
    let mut list_of = "";
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if indent == 2 && t.ends_with(':') {
            section = match t.trim_end_matches(':') {
                "ethernets" | "bonds" | "bridges" | "vlans" | "wifis" => "devices",
                _ => "",
            };
            list_of = "";
        } else if section == "devices" && indent == 4 && t.ends_with(':') {
            interfaces.push(t.trim_end_matches(':').to_owned());
            list_of = "";
        } else if let Some(v) = t.strip_prefix("dhcp4:") {
            dhcp4 |= matches!(clean(v).as_str(), "true" | "yes");
            list_of = "";
        } else if t == "addresses:" {
            list_of = "addresses";
        } else if t == "nameservers:" {
            list_of = "nameservers";
        } else if let Some(v) = t.strip_prefix("addresses:") {
            // `addresses: [10.0.0.2/24]` in one line.
            let v = v.trim().trim_start_matches('[').trim_end_matches(']');
            let items = v.split(',').map(clean).filter(|s| !s.is_empty());
            if list_of == "nameservers"
                || line.trim_start().starts_with("addresses:") && indent >= 8
            {
                nameservers.extend(items);
            } else {
                static_addresses.extend(items);
            }
        } else if let Some(item) = t.strip_prefix("- ") {
            match list_of {
                "addresses" => static_addresses.push(clean(item)),
                "nameservers" => nameservers.push(clean(item)),
                _ => {}
            }
        }
    }
    File {
        path: path.to_owned(),
        text: text.chars().take(20_000).collect(),
        interfaces,
        dhcp4,
        static_addresses,
        nameservers,
    }
}

/// The files of `etc/netplan` under `root`, in the order netplan reads them.
pub fn read(root: &Path) -> Vec<File> {
    let Ok(entries) = std::fs::read_dir(root.join("etc/netplan")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".yaml"))
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|n| {
            let path = root.join("etc/netplan").join(n);
            let text = std::fs::read_to_string(&path).ok()?;
            Some(summarize(&format!("/etc/netplan/{n}"), &text))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typical_file_is_summarized() {
        let text = "network:\n  version: 2\n  ethernets:\n    ens3:\n      dhcp4: true\n    ens4:\n      addresses:\n        - 10.0.0.2/24\n      nameservers:\n        addresses: [1.1.1.1, 9.9.9.9]\n";
        let f = summarize("/etc/netplan/x.yaml", text);
        assert_eq!(f.interfaces, ["ens3", "ens4"]);
        assert!(f.dhcp4);
        assert_eq!(f.static_addresses, ["10.0.0.2/24"]);
        assert_eq!(f.nameservers, ["1.1.1.1", "9.9.9.9"]);
    }

    #[test]
    fn a_folder_without_netplan_is_an_empty_list() {
        assert!(read(Path::new("/nonexistent-root")).is_empty());
    }
}
