//! The list of things the interface may ask a server to do. Everything that ends up in a remote
//! command is built here from checked values; nothing from the browser is passed through.
use serde_json::Value;
use std::time::Duration;

pub const PROFILES: [&str; 6] = [
    "common",
    "web",
    "database",
    "blockchain",
    "low-latency",
    "files",
];
pub const FIXES: [&str; 4] = [
    "ssh-root-login-off",
    "ssh-password-off",
    "auto-updates-on",
    "firewall-ufw",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Json,
    Text,
    /// Markdown that becomes the downloadable page here.
    Report,
}

#[derive(Debug)]
pub struct Step {
    /// Arguments of `ht`.
    pub args: Vec<String>,
    /// Sent to `ht` before the words: the list of updates the person agreed to.
    pub expect: Option<String>,
    /// Lines typed into `ht` when it asks.
    pub words: Vec<&'static str>,
    pub output: Output,
    pub timeout: Duration,
    /// Confirmations may not wait behind other work on the same server: a timer is running.
    pub urgent: bool,
    /// `ht` reports how far apt is with `@progress` lines.
    pub progress: bool,
}

fn text<'a>(params: &'a Value, key: &str) -> &'a str {
    params[key].as_str().unwrap_or_default()
}

fn strings(params: &Value, key: &str) -> Result<Vec<String>, String> {
    params[key]
        .as_array()
        .ok_or_else(|| format!("{key} must be a list"))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{key} must be a list of text"))
        })
        .collect()
}

/// The same rule as the engine: a Debian package name, never an option.
pub fn valid_package(name: &str) -> bool {
    name.len() <= 200
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.:".contains(c))
        && !name.ends_with('-')
}

fn valid_version(version: &str) -> bool {
    version.len() <= 200
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.:~".contains(c))
}

/// Names from the catalogue; `ht` refuses anything that is not in it.
fn programs(params: &Value) -> Result<Vec<String>, String> {
    let names = strings(params, "names")?;
    if names.is_empty() || names.len() > 200 || !names.iter().all(|n| valid_package(n)) {
        return Err("Tick the programs to install".into());
    }
    Ok(names)
}

/// The repositories shown in the preview, as `ht` described them.
fn repositories(params: &Value) -> Result<String, String> {
    let pins = strings(params, "repositories")?;
    if pins.len() > 50
        || pins
            .iter()
            .any(|p| p.len() > 2000 || p.chars().any(char::is_control))
    {
        return Err("Unexpected repository list".into());
    }
    Ok(serde_json::json!(pins).to_string())
}

/// The previewed packages as `[[name, old, new], ...]`. `old` is empty for a new one.
/// `unknown` allows the `(latest)` that stands for a version apt cannot know yet.
fn previewed(params: &Value, unknown: bool) -> Result<String, String> {
    let list = params["plan"]
        .as_array()
        .filter(|list| !list.is_empty())
        .ok_or("Preview the updates first")?;
    let mut lines = Vec::with_capacity(list.len());
    for package in list {
        let (name, old, new) = (
            text(package, "name"),
            package["old"].as_str(),
            text(package, "new"),
        );
        let old = old.ok_or("Unexpected package list")?;
        let known = !new.is_empty() && valid_version(new);
        if !valid_package(name) || !valid_version(old) || !(known || unknown && new == "(latest)") {
            return Err("Unexpected package list".into());
        }
        lines.push([name, old, new]);
    }
    Ok(serde_json::json!(lines).to_string())
}

/// The packages a removal preview listed, as `ht` expects them back: name and version, and
/// nothing for the new version.
fn removal_list(params: &Value) -> Result<String, String> {
    let list = params["plan"]
        .as_array()
        .filter(|list| !list.is_empty())
        .ok_or("Preview the removal first")?;
    let mut lines = Vec::with_capacity(list.len());
    for package in list {
        let (name, old) = (text(package, "name"), text(package, "old"));
        if !valid_package(name) || !valid_version(old) {
            return Err("Unexpected package list".into());
        }
        lines.push([name, old, ""]);
    }
    Ok(serde_json::json!(lines).to_string())
}

pub fn valid_service(name: &str) -> bool {
    name.len() <= 200
        && name.ends_with(".service")
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-\\".contains(c))
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_digit())
        && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

fn valid_peer(peer: &str) -> bool {
    peer.rsplit_once(':').is_some_and(|(host, port)| {
        crate::ssh::valid_host(host.trim_matches(['[', ']'])) && port.parse::<u16>().is_ok()
    })
}

fn choice<'a>(params: &'a Value, key: &str, allowed: &[&str]) -> Result<&'a str, String> {
    let value = text(params, key);
    allowed
        .contains(&value)
        .then_some(value)
        .ok_or_else(|| format!("unknown {key}"))
}

/// A service name that cannot be read as an option.
fn unit(params: &Value) -> Result<String, String> {
    let name = text(params, "name");
    let plain = name.ends_with(".service")
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-\\:".contains(c));
    plain
        .then(|| name.to_owned())
        .ok_or_else(|| "Unknown service".into())
}

/// A user or group name.
/// A kernel version as kernel.org names it: 6.12 or 6.12.3.
fn version(params: &Value, key: &str) -> Result<String, String> {
    let v = text(params, key);
    let parts: Vec<&str> = v.split('.').collect();
    if (parts.len() == 2 || parts.len() == 3)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
    {
        Ok(v.to_owned())
    } else {
        Err("The kernel version looks like 6.12 or 6.12.3".into())
    }
}

/// Your own name in a kernel's release: small letters, digits and dashes.
fn label(name: &str) -> Result<String, String> {
    if !name.is_empty()
        && name.len() <= 24
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        Ok(name.to_owned())
    } else {
        Err("The name is small letters, digits and dashes, at most 24".into())
    }
}

/// A kernel release such as 6.12.3-ht-low-latency.
fn release(params: &Value) -> Result<String, String> {
    let r = text(params, "release");
    if r.len() < 60
        && r.starts_with(|c: char| c.is_ascii_digit())
        && (r.contains("-ht-") || r.contains("-tw-"))
        && r.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.+~".contains(&b))
    {
        Ok(r.to_owned())
    } else {
        Err("Unexpected kernel release".into())
    }
}

fn person(params: &Value, key: &str) -> Result<String, String> {
    let name = text(params, key);
    let plain = !name.starts_with('-')
        && !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    plain
        .then(|| name.to_owned())
        .ok_or_else(|| format!("Unexpected {key}"))
}

/// One line that looks like a public key; the server checks it again.
fn public_key(params: &Value) -> Result<String, String> {
    let key = text(params, "key").trim();
    let plain = (key.starts_with("ssh-") || key.starts_with("ecdsa-") || key.starts_with("sk-"))
        && key.len() < 2000
        && !key.chars().any(char::is_control);
    plain
        .then(|| key.to_owned())
        .ok_or_else(|| "This is not a public SSH key".into())
}

/// A full path without tricks; the server applies its own, stricter rules.
/// One argument with no spaces that cannot be taken for an option.
fn word_of(params: &Value, key: &str) -> Result<String, String> {
    let value = text(params, key);
    if value.is_empty()
        || value.len() > 253
        || value.starts_with('-')
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!("Fill in {key}, without spaces"));
    }
    Ok(value.to_owned())
}

fn folder_path(params: &Value) -> Result<&str, String> {
    let path = text(params, "path");
    let plain = path.starts_with('/')
        && path.len() < 512
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|part| part == "..");
    plain
        .then_some(path)
        .ok_or_else(|| "Unexpected path".into())
}

/// Several files or folders, each a full path.
fn paths(params: &Value) -> Result<Vec<String>, String> {
    let paths = strings(params, "paths")?;
    if paths.is_empty() || paths.len() > 500 {
        return Err("Choose what to do this with".into());
    }
    paths
        .iter()
        .map(|p| folder_path(&serde_json::json!({ "path": p })).map(str::to_owned))
        .collect()
}

/// The contents of a file as base64, on their way to the server.
fn contents(params: &Value) -> Result<String, String> {
    let data = text(params, "data");
    data.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        .then(|| data.to_owned())
        .ok_or_else(|| "Unexpected file contents".into())
}

/// A container name as Docker allows it: nothing that could be read as an option.
fn container(params: &Value) -> Result<String, String> {
    let name = text(params, "name");
    let mut chars = name.chars();
    (name.len() <= 128
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)))
    .then(|| name.to_owned())
    .ok_or_else(|| "Unexpected container name".to_owned())
}

fn id(params: &Value) -> Result<String, String> {
    let value = text(params, "id");
    valid_id(value)
        .then(|| value.to_owned())
        .ok_or_else(|| "invalid change ID".into())
}

/// The words the person has to type for this request. The interface asks for exactly these.
pub fn required_words(action: &str, params: &Value) -> Vec<&'static str> {
    match action {
        "upgrade" => vec!["UPGRADE"],
        "install" => vec!["INSTALL"],
        "remove" => vec!["REMOVE"],
        "restart" | "docker-restart" => vec!["RESTART"],
        "docker-start" => vec!["START"],
        "docker-remove" => vec!["REMOVE"],
        "clean" => vec!["CLEAN"],
        "delete" => vec!["DELETE"],
        "rotate-add" => vec!["ROTATE"],
        "rotate-remove" | "cis-undo" => vec!["UNDO"],
        "cis-fix" => vec!["FIX"],
        "backup-setup" | "backup-off" => vec!["BACKUP"],
        "alerts-set" | "alerts-off" => vec!["ALERTS"],
        "proc-stop" => vec!["STOP"],
        "timer-run" | "exec" => vec!["RUN"],
        "timer-on" | "timer-off" => vec!["TIMER"],
        "job-add" | "job-remove" => vec!["JOB"],
        "reboot" => vec!["REBOOT"],
        "cert-renew" => vec!["RENEW"],
        "site-add" | "site-remove" => vec!["SITE"],
        "compose-save" => vec!["SAVE"],
        "compose-apply" => vec!["APPLY"],
        "compose-update" => vec!["UPDATE"],
        "compose-restart" => vec!["RESTART"],
        "compose-back" => vec!["BACK"],
        "backup-restore" => vec!["RESTORE"],
        "swap-create" | "swap-remove" => vec!["SWAP"],
        "wg-setup" | "wg-add" | "wg-remove" | "wg-off" => vec!["VPN"],
        "f2b-on" | "f2b-off" | "f2b-unban" => vec!["GUARD"],
        "autoupd-on" | "autoupd-off" => vec!["UPDATES"],
        "trend-on" | "trend-off" => vec!["TREND"],
        "drift-save" => vec!["BASELINE"],
        "kernel-build" => vec!["BUILD KERNEL"],
        "kernel-build-stop" => vec!["STOP"],
        "kernel-install" => vec!["INSTALL KERNEL"],
        "kernel-trial" => vec!["TRIAL BOOT"],
        "kernel-baseline" | "kernel-measure" => vec!["MEASURE"],
        "kernel-decide" => vec!["MAKE DEFAULT"],
        "kernel-revert" => vec!["REVERT KERNEL"],
        "kernel-remove" => vec!["REMOVE KERNEL"],
        "backup-delete" => vec!["DELETE"],
        "repo-keys" => vec!["KEY"],
        "file-put" => vec!["UPLOAD"],
        "file-save" => vec!["SAVE"],
        "file-mkdir" => vec!["CREATE"],
        "file-move" => vec!["MOVE"],
        "file-copy" => vec!["COPY"],
        "file-delete" => vec!["DELETE"],
        "file-mode" | "file-owner" => vec!["CHANGE"],
        "svc-start" => vec!["START"],
        "svc-stop" => vec!["STOP"],
        "svc-restart" => vec!["RESTART"],
        "svc-enable" => vec!["ENABLE"],
        "svc-disable" => vec!["DISABLE"],
        "account-add" | "account-key" => vec!["ADD"],
        "account-group" | "account-perms" => vec!["CHANGE"],
        "account-remove" | "account-key-remove" => vec!["REMOVE"],
        "account-lock" if params["unlock"] == true => vec!["UNLOCK"],
        "account-lock" => vec!["LOCK"],
        "firewall" => vec!["FIREWALL"],
        "docker-stop" => vec!["STOP"],
        "fix-apply" if text(params, "fix") == "ssh-password-off" => vec!["APPLY", "KEY LOGIN OK"],
        "fix-apply" => vec!["APPLY"],
        "fix-confirm" | "net-confirm" => vec!["ACCESS OK"],
        "fix-rollback" | "rollback" => vec!["ROLLBACK"],
        "measure" => vec!["MEASURE"],
        "apply" if params["reboot"] == true => vec!["APPLY", "WITH REBOOT"],
        "apply" => vec!["APPLY"],
        _ => Vec::new(),
    }
}

pub fn build(action: &str, params: &Value, consent: &[String]) -> Result<Step, String> {
    let words = required_words(action, params);
    for word in &words {
        if !consent.iter().any(|c| c == word) {
            return Err(format!("Type {word} to confirm; nothing was changed"));
        }
    }
    let mut output = Output::Json;
    let mut minutes = 10;
    let mut urgent = false;
    let mut expect = None;
    let mut progress = false;
    let list = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let selection = |args: &mut Vec<String>| -> Result<(), String> {
        match choice(params, "mode", &["all", "security", "selected"])? {
            "all" => args.push("--all".into()),
            "security" => args.push("--security".into()),
            _ => {
                let names = strings(params, "packages")?;
                if names.is_empty() {
                    return Err("No package is selected".into());
                }
                for name in names {
                    if !valid_package(&name) {
                        return Err(format!("Unexpected package name `{name}`"));
                    }
                    args.push("--package".into());
                    args.push(name);
                }
            }
        }
        Ok(())
    };
    let args = match action {
        "overview" => list(&["overview", "--json"]),
        "diagnose" => {
            let seconds = params["seconds"].as_u64().unwrap_or(5).clamp(1, 60);
            let mut args = list(&["diagnose", "--json", "--seconds"]);
            args.push(seconds.to_string());
            let peer = text(params, "peer");
            if !peer.is_empty() {
                if !valid_peer(peer) {
                    return Err("The peer must look like host:port".into());
                }
                args.extend(["--peer".to_owned(), peer.to_owned()]);
            }
            args
        }
        "containers" => list(&["containers", "--json"]),
        "metrics" => {
            minutes = 1;
            list(&["metrics", "--json"])
        }
        "docker" => list(&["docker", "list", "--json"]),
        "docker-usage" => list(&["docker", "usage"]),
        "nettool" => {
            minutes = 2;
            let tool = choice(
                params,
                "tool",
                &[
                    "ping", "dig", "whois", "trace", "port", "tls", "http", "iperf3",
                ],
            )?;
            let target = text(params, "target").trim();
            let ok = if tool == "http" {
                target.starts_with("http://") || target.starts_with("https://")
            } else {
                !target.starts_with('-')
            };
            // A host name for most tools; an address with a path only for http.
            let allowed = if tool == "http" {
                "-._~:/?#[]@&=%+"
            } else {
                "-._:"
            };
            let plain = target.len() <= 500
                && !target.is_empty()
                && ok
                && target
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || allowed.contains(c));
            if !plain {
                return Err(
                    "The target must be a host name, an address or an http(s) address".into(),
                );
            }
            let record = choice(
                params,
                "record",
                &["A", "AAAA", "MX", "NS", "TXT", "CNAME", "SOA", "ANY"],
            )
            .unwrap_or("A");
            let mut args = list(&["nettool", "--json", tool, target, "--record", record]);
            if let Some(port) = params["port"].as_u64().filter(|p| (1..=65535).contains(p)) {
                args.extend(["--port".to_owned(), port.to_string()]);
            }
            let seconds = params["seconds"].as_u64().unwrap_or(5).clamp(1, 30);
            args.extend(["--seconds".to_owned(), seconds.to_string()]);
            if params["reverse"] == true {
                args.push("--reverse".into());
            }
            args
        }
        "access" => list(&["access", "--json"]),
        "tree" => {
            minutes = 3;
            list(&["tree", folder_path(params)?])
        }
        "delete" => {
            output = Output::Text;
            vec!["delete".into(), folder_path(params)?.into()]
        }
        // Browsing answers a click: it waits for nothing.
        "files" => {
            urgent = true;
            let path = if text(params, "path").is_empty() {
                "/"
            } else {
                folder_path(params)?
            };
            list(&["files", "list", "--json", "--", path])
        }
        "file-view" => {
            urgent = true;
            list(&["files", "view", "--json", "--", folder_path(params)?])
        }
        "file-get" => {
            minutes = 15;
            let mut args = list(&["files", "get", "--"]);
            args.extend(paths(params)?);
            args
        }
        "file-put" => {
            output = Output::Text;
            minutes = 15;
            expect = Some(contents(params)?);
            list(&["files", "put", "--", folder_path(params)?])
        }
        "file-mkdir" => {
            output = Output::Text;
            list(&["files", "mkdir", "--", folder_path(params)?])
        }
        "file-delete" => {
            output = Output::Text;
            let mut args = list(&["files", "delete", "--"]);
            args.extend(paths(params)?);
            args
        }
        "file-save" => {
            output = Output::Text;
            expect = Some(contents(params)?);
            list(&["files", "save", "--", folder_path(params)?])
        }
        "file-move" | "file-copy" => {
            output = Output::Text;
            minutes = 30;
            let verb = action.trim_start_matches("file-");
            let to = folder_path(&serde_json::json!({ "path": text(params, "to") }))?.to_owned();
            let mut args = list(&["files", verb, "--"]);
            args.extend(paths(params)?);
            args.push(to);
            args
        }
        "file-mode" => {
            output = Output::Text;
            let mode = text(params, "mode");
            if mode.len() != 3 || !mode.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
                return Err("Permissions are three digits, such as 644 or 755".into());
            }
            list(&["files", "mode", "--", folder_path(params)?, mode])
        }
        "file-owner" => {
            output = Output::Text;
            let owner = text(params, "owner");
            if owner.is_empty()
                || owner.starts_with('-')
                || !owner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
            {
                return Err("A user, or user:group".into());
            }
            list(&["files", "owner", "--", folder_path(params)?, owner])
        }
        "rotate-list" => list(&["logrotate", "list", "--json"]),
        "rotate-add" | "rotate-remove" => {
            output = Output::Text;
            let verb = action.trim_start_matches("rotate-");
            vec!["logrotate".into(), verb.into(), folder_path(params)?.into()]
        }
        "cis-fix" | "cis-undo" => {
            output = Output::Text;
            let fix = text(params, "fix");
            let plain = fix.starts_with("sysctl:") || fix.starts_with("mode:/");
            if !plain
                || !fix
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ":._/-".contains(c))
            {
                return Err("Unknown fix".into());
            }
            let flag = if action == "cis-fix" {
                "--fix"
            } else {
                "--undo"
            };
            list(&["compliance", flag, fix])
        }
        "health" => list(&["health", "--json"]),
        "repo-keys" => {
            output = Output::Text;
            minutes = 15;
            list(&["updates", "fix-keys"])
        }
        "svc-list" => list(&["service", "list", "--json"]),
        "svc-log" => {
            output = Output::Text;
            vec!["service".into(), "log".into(), unit(params)?]
        }
        "svc-start" | "svc-stop" | "svc-restart" | "svc-enable" | "svc-disable" => {
            output = Output::Text;
            let verb = action.trim_start_matches("svc-");
            vec!["service".into(), verb.into(), unit(params)?]
        }
        "accounts" => list(&["account", "list", "--json"]),
        "account-add" => {
            output = Output::Text;
            let mut args = list(&["account", "add"]);
            args.push(person(params, "name")?);
            args.extend(["--key".to_owned(), public_key(params)?]);
            if params["sudo"] == true {
                args.push("--sudo".into());
            }
            args
        }
        "account-key" => {
            output = Output::Text;
            vec![
                "account".into(),
                "key".into(),
                person(params, "name")?,
                public_key(params)?,
            ]
        }
        "account-remove" => {
            output = Output::Text;
            let mut args = list(&["account", "remove"]);
            args.push(person(params, "name")?);
            if params["home"] == true {
                args.push("--home".into());
            }
            args
        }
        "account-key-remove" => {
            output = Output::Text;
            let fingerprint = text(params, "fingerprint");
            if !fingerprint.starts_with("SHA256:")
                || fingerprint.len() > 80
                || fingerprint
                    .chars()
                    .any(|c| !(c.is_ascii_alphanumeric() || "+/=:".contains(c)))
            {
                return Err("unexpected key fingerprint".into());
            }
            vec![
                "account".into(),
                "remove-key".into(),
                person(params, "name")?,
                fingerprint.to_owned(),
            ]
        }
        "account-group" => {
            output = Output::Text;
            let mut args = list(&["account", "group"]);
            args.push(person(params, "name")?);
            args.push(person(params, "group")?);
            if params["remove"] == true {
                args.push("--remove".into());
            }
            args
        }
        "account-lock" => {
            output = Output::Text;
            let mut args = list(&["account", "lock"]);
            args.push(person(params, "name")?);
            if params["unlock"] == true {
                args.push("--unlock".into());
            }
            args
        }
        "account-perms" => {
            output = Output::Text;
            minutes = 30;
            let mut args = list(&["account", "perms"]);
            args.push(folder_path(params)?.to_owned());
            args.extend(["--owner".to_owned(), person(params, "owner")?]);
            args.extend(["--group".to_owned(), person(params, "group")?]);
            let access = choice(params, "access", &["private", "team", "public"])?;
            args.extend(["--access".to_owned(), access.to_owned()]);
            args
        }
        "backup" => list(&["backup", "status", "--json"]),
        "backup-setup" => {
            output = Output::Text;
            let mut args = list(&["backup", "setup"]);
            let paths = strings(params, "paths")?;
            if paths.is_empty() {
                return Err("Choose what to back up".into());
            }
            for path in &paths {
                let path = folder_path(&serde_json::json!({ "path": path }))?.to_owned();
                args.extend(["--path".to_owned(), path]);
            }
            let keep = params["keep"].as_u64().unwrap_or(7).clamp(1, 60);
            args.extend(["--keep".to_owned(), keep.to_string()]);
            if params["databases"] == true {
                args.push("--databases".to_owned());
            }
            let to = text(params, "to");
            if !to.is_empty() {
                if to.len() > 300 || to.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    return Err("The destination has spaces in it".into());
                }
                args.extend(["--to".to_owned(), to.to_owned()]);
                // The keys go on standard input, not into a list of processes.
                if to.starts_with("s3://") {
                    expect = Some(text(params, "secret").replace(['\r', '\n'], ""));
                }
            }
            args
        }
        "backup-run" | "backup-verify" => {
            output = Output::Text;
            minutes = 120;
            list(&["backup", action.trim_start_matches("backup-")])
        }
        "alerts" => list(&["alerts", "status", "--json"]),
        "system" => list(&["system", "list", "--json"]),
        "reboot" => {
            output = Output::Text;
            list(&["reboot"])
        }
        "web" => list(&["web", "list", "--json"]),
        "cert-renew" => {
            output = Output::Text;
            minutes = 10;
            let mut args = list(&["web", "renew", &word_of(params, "name")?]);
            if params["force"] == true {
                args.push("--force".to_owned());
            }
            args
        }
        "site-add" => {
            output = Output::Text;
            minutes = 10;
            let domain = word_of(params, "domain")?;
            let mut args = list(&["web", "add", &domain, &word_of(params, "to")?]);
            if !text(params, "email").is_empty() {
                args.extend(["--email".to_owned(), word_of(params, "email")?]);
            }
            args
        }
        "site-remove" => {
            output = Output::Text;
            list(&["web", "remove", &word_of(params, "domain")?])
        }
        "compose" => list(&["compose", "list", "--json"]),
        "compose-show" => {
            output = Output::Text;
            list(&["compose", "show", &container(params)?])
        }
        "compose-save" | "compose-apply" | "compose-update" | "compose-restart"
        | "compose-back" => {
            output = Output::Text;
            minutes = 30;
            if action == "compose-save" {
                let content = text(params, "content");
                // One line of JSON: the file's own line breaks are escaped in it.
                expect = Some(serde_json::json!({ "content": content }).to_string());
            }
            let verb = action.trim_start_matches("compose-");
            list(&["compose", verb, &container(params)?])
        }
        "schedule" => list(&["timers", "list", "--json"]),
        "exec" => {
            output = Output::Text;
            minutes = 6;
            let command = text(params, "command");
            if command.trim().is_empty() || command.len() > 4000 {
                return Err("Write a command, up to 4000 characters".into());
            }
            // One line of JSON on standard input: the command goes through no shell here.
            expect = Some(serde_json::json!({ "command": command }).to_string());
            list(&["exec"])
        }
        "timer-run" | "timer-on" | "timer-off" => {
            output = Output::Text;
            let unit = word_of(params, "unit")?;
            list(&["timers", action.trim_start_matches("timer-"), &unit])
        }
        "job-add" => {
            output = Output::Text;
            // One line on standard input: the command has spaces and quotes in it.
            expect = Some(
                serde_json::json!({
                    "name": text(params, "name"),
                    "schedule": text(params, "schedule"),
                    "user": text(params, "user"),
                    "command": text(params, "command"),
                })
                .to_string(),
            );
            list(&["timers", "add"])
        }
        "job-remove" => {
            output = Output::Text;
            list(&["timers", "remove", &word_of(params, "name")?])
        }
        "proc-stop" => {
            output = Output::Text;
            let pid = params["pid"].as_u64().ok_or("which process")?;
            let name = text(params, "name");
            // It goes to the server as one argument; the shell there must not read into it.
            if name.is_empty()
                || name.len() > 64
                || name.starts_with('-')
                || name.chars().any(char::is_control)
            {
                return Err("unexpected process name".into());
            }
            list(&["system", "stop", &pid.to_string(), name])
        }
        "alerts-set" => {
            output = Output::Text;
            // One line on standard input, so that the token is in no list of processes.
            expect = Some(params.to_string());
            list(&["alerts", "set"])
        }
        "alerts-test" | "alerts-off" => {
            output = Output::Text;
            list(&["alerts", action.trim_start_matches("alerts-")])
        }
        "backup-off" => {
            output = Output::Text;
            list(&["backup", "off"])
        }
        "backup-delete" => {
            output = Output::Text;
            let name = text(params, "name");
            let plain = (name.starts_with("backup-") || name.starts_with("restore-"))
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
            if !plain {
                return Err("Unknown archive".into());
            }
            list(&["backup", "delete", name])
        }
        "backup-restore" => {
            output = Output::Text;
            minutes = 120;
            let name = text(params, "name");
            let plain = name.starts_with("backup-")
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-.".contains(c));
            if !plain {
                return Err("Unknown archive".into());
            }
            list(&["backup", "restore", name])
        }
        "compliance" => list(&["compliance", "--json"]),
        "cve" => {
            // One changelog per source package, a few seconds each.
            minutes = 20;
            list(&["updates", "cve", "--json"])
        }
        "disk" => {
            minutes = 4;
            let mut args = list(&["disk", "--json"]);
            if params["folders"] == true {
                args.push("--folders".into());
            }
            args
        }
        "clean" => {
            minutes = 30;
            output = Output::Text;
            const KINDS: [&str; 14] = [
                "apt-cache",
                "unused-packages",
                "journal",
                "old-logs",
                "big-logs",
                "docker-logs",
                "crash-dumps",
                "temp-files",
                "user-caches",
                "snap-old",
                "docker-cache",
                "docker-images",
                "docker-unused",
                "docker-containers",
            ];
            let what = strings(params, "what")?;
            if what.is_empty() || !what.iter().all(|w| KINDS.contains(&w.as_str())) {
                return Err("Choose what to clean".into());
            }
            let mut args = list(&["clean"]);
            args.extend(what);
            args
        }
        "firewall" => {
            output = Output::Text;
            let action = choice(params, "action", &["allow", "deny", "delete"])?;
            let port = params["port"]
                .as_u64()
                .filter(|p| (1..=65535).contains(p))
                .ok_or("A port from 1 to 65535")?;
            let proto = choice(params, "proto", &["tcp", "udp"])?;
            vec![
                "firewall".into(),
                action.into(),
                port.to_string(),
                "--proto".into(),
                proto.into(),
            ]
        }
        "kernel-check" | "kernel-status" => {
            output = Output::Text;
            vec!["kernel".into(), action.trim_start_matches("kernel-").into()]
        }
        "f2b" => list(&["fail2ban", "status", "--json"]),
        "f2b-on" | "f2b-off" => {
            output = Output::Text;
            minutes = 10;
            vec!["fail2ban".into(), action.trim_start_matches("f2b-").into()]
        }
        "f2b-unban" => {
            output = Output::Text;
            let address = text(params, "address");
            if address.parse::<std::net::IpAddr>().is_err() {
                return Err("That is not an IP address".into());
            }
            vec!["fail2ban".into(), "unban".into(), address.to_owned()]
        }
        "autoupd" => list(&["autoupdates", "status", "--json"]),
        "autoupd-on" | "autoupd-off" => {
            output = Output::Text;
            minutes = 10;
            vec![
                "autoupdates".into(),
                action.trim_start_matches("autoupd-").into(),
            ]
        }
        "imgs" => list(&["images", "list"]),
        "imgscan" => {
            minutes = 20;
            let image = text(params, "image");
            if image.is_empty()
                || image.starts_with('-')
                || !image
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/:._-@".contains(c))
            {
                return Err("That is not an image name".into());
            }
            vec!["images".into(), "scan".into(), image.to_owned()]
        }
        "trend" => list(&["trend", "status"]),
        "drift" => list(&["drift", "status"]),
        "drift-save" => {
            output = Output::Text;
            list(&["drift", "save"])
        }
        "trend-on" | "trend-off" => {
            output = Output::Text;
            vec!["trend".into(), action.trim_start_matches("trend-").into()]
        }
        "trend-read" => {
            let hours = params["hours"].as_u64().unwrap_or(24).clamp(1, 168);
            vec![
                "trend".into(),
                "read".into(),
                "--hours".into(),
                hours.to_string(),
            ]
        }
        "dbs" => list(&["databases"]),
        "hardware" => list(&["hardware"]),
        "smart" => list(&["smart"]),
        "wg" => list(&["wireguard", "status"]),
        "wg-setup" => {
            output = Output::Text;
            minutes = 5;
            let endpoint = params["endpoint"].as_str().unwrap_or("").trim().to_owned();
            if endpoint.is_empty()
                || endpoint.starts_with('-')
                || !endpoint
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
            {
                return Err(
                    "Write the address devices connect to: the server's IP or its name".into(),
                );
            }
            let port = params["port"].as_u64().unwrap_or(51820);
            if !(1024..=65535).contains(&port) {
                return Err("The port is from 1024 to 65535".into());
            }
            vec![
                "wireguard".into(),
                "setup".into(),
                "--endpoint".into(),
                endpoint,
                "--port".into(),
                port.to_string(),
            ]
        }
        "wg-add" => {
            output = Output::Text;
            let name = params["name"].as_str().unwrap_or("").trim().to_owned();
            if name.is_empty()
                || name.len() > 32
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Err("A name is letters, digits, - and _ (up to 32)".into());
            }
            let mut args = vec!["wireguard".to_owned(), "add".into(), name];
            if params["full_tunnel"] == true {
                args.push("--full-tunnel".into());
            }
            if let Some(dns) = params["dns"]
                .as_str()
                .map(str::trim)
                .filter(|d| !d.is_empty())
            {
                if !dns
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || ".:".contains(c))
                {
                    return Err("The DNS server must be an IP address".into());
                }
                args.push("--dns".into());
                args.push(dns.to_owned());
            }
            args
        }
        "wg-remove" => {
            output = Output::Text;
            let name = params["name"].as_str().unwrap_or("").to_owned();
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Err("Which device?".into());
            }
            vec!["wireguard".into(), "remove".into(), name]
        }
        "wg-off" => {
            output = Output::Text;
            list(&["wireguard", "off"])
        }
        "swap" => list(&["swap", "status", "--json"]),
        "swap-create" => {
            output = Output::Text;
            minutes = 5;
            let mib = params["mib"].as_u64().unwrap_or(0);
            if !(256..=16384).contains(&mib) {
                return Err("The size is from 256 to 16384 MiB".into());
            }
            vec![
                "swap".into(),
                "create".into(),
                "--mib".into(),
                mib.to_string(),
            ]
        }
        "swap-remove" => {
            output = Output::Text;
            list(&["swap", "remove"])
        }
        "kernel-state" => list(&["kernel", "state"]),
        "kernel-build-status" => list(&["kernel", "build-status", "--json"]),
        "kernel-build-stop" => {
            output = Output::Text;
            list(&["kernel", "build-stop"])
        }
        "kernel-build" => {
            output = Output::Text;
            let mut args = list(&["kernel", "build"]);
            args.push(choice(params, "profile", &PROFILES)?.into());
            args.extend(["--kernel".into(), version(params, "version")?]);
            let name = text(params, "name");
            if !name.is_empty() {
                args.extend(["--name".into(), label(name)?]);
            }
            args
        }
        "kernel-install" => {
            output = Output::Text;
            minutes = 15;
            list(&["kernel", "install"])
        }
        "kernel-trial" | "kernel-remove" => {
            output = Output::Text;
            minutes = 20;
            let verb = action.trim_start_matches("kernel-");
            vec!["kernel".into(), verb.into(), release(params)?]
        }
        "kernel-baseline" | "kernel-measure" => {
            output = Output::Text;
            minutes = 40;
            let mut args = list(&["kernel", action.trim_start_matches("kernel-")]);
            if params["cpu_only"] == true {
                args.push("--cpu-only".into());
            }
            args
        }
        "kernel-decide" | "kernel-revert" => {
            output = Output::Text;
            vec!["kernel".into(), action.trim_start_matches("kernel-").into()]
        }
        "kernel-template" => {
            output = Output::Text;
            let profile = choice(params, "profile", &PROFILES)?;
            vec!["kernel".into(), "template".into(), profile.into()]
        }
        "docker-plan" => vec![
            "docker".into(),
            "plan".into(),
            container(params)?,
            "--json".into(),
        ],
        "docker-remove" => {
            minutes = 3;
            output = Output::Text;
            let mut args = vec!["docker".into(), "remove".into(), container(params)?];
            if params["volumes"] == true {
                args.push("--volumes".into());
            }
            if params["image"] == true {
                args.push("--image".into());
            }
            args
        }
        "logs" => {
            let priority = choice(params, "priority", &["err", "warning", "info"])?;
            let since = choice(params, "since", &["15m", "1h", "1d", "7d"])?;
            let lines = params["lines"]
                .as_u64()
                .unwrap_or(300)
                .clamp(20, 1000)
                .to_string();
            let mut args = list(&[
                "logs",
                "--json",
                "--priority",
                priority,
                "--since",
                since,
                "--lines",
                &lines,
            ]);
            let unit = text(params, "unit").trim();
            if !unit.is_empty() {
                // The same rule as on the server: a service name, never an option.
                let ok = unit.len() <= 200
                    && !unit.starts_with('-')
                    && unit
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "@._:-\\".contains(c));
                if !ok {
                    return Err("Unexpected service name".into());
                }
                args.push("--unit".into());
                args.push(unit.to_owned());
            }
            args
        }
        "docker-logs" => {
            output = Output::Text;
            let name = container(params)?;
            let tail = params["tail"]
                .as_u64()
                .unwrap_or(200)
                .clamp(10, 2000)
                .to_string();
            vec!["docker".into(), "logs".into(), name, "--tail".into(), tail]
        }
        "docker-start" | "docker-stop" | "docker-restart" => {
            output = Output::Text;
            let verb = action.trim_start_matches("docker-");
            vec!["docker".into(), verb.into(), container(params)?]
        }
        "updates" => list(&["updates", "list", "--json"]),
        "refresh" => {
            output = Output::Text;
            progress = true;
            list(&["updates", "refresh", "--progress"])
        }
        "preview-upgrade" => {
            let mut args = list(&["updates", "preview", "--json"]);
            selection(&mut args)?;
            args
        }
        "upgrade" => {
            output = Output::Text;
            minutes = 120;
            progress = true;
            let mut args = list(&["updates", "apply", "--expect-stdin", "--progress"]);
            selection(&mut args)?;
            // Whatever the selection, only the list that was shown may be installed.
            expect = Some(previewed(params, false)?);
            args
        }
        "programs" => list(&["programs", "list", "--json"]),
        "preview-programs" => {
            let mut args = list(&["programs", "preview", "--json"]);
            args.extend(programs(params)?);
            args
        }
        "preview-remove" => {
            let mut args = list(&["programs", "preview-remove", "--json"]);
            args.extend(programs(params)?);
            args
        }
        "remove" => {
            output = Output::Text;
            progress = true;
            minutes = 60;
            let mut args = list(&["programs", "remove", "--expect-stdin", "--progress"]);
            args.extend(programs(params)?);
            // Only what was shown may be removed.
            expect = Some(removal_list(params)?);
            args
        }
        "install" => {
            output = Output::Text;
            progress = true;
            minutes = 120;
            let mut args = list(&["programs", "install", "--expect-stdin", "--progress"]);
            args.extend(programs(params)?);
            // Only the packages and repositories that were shown.
            expect = Some(format!(
                "{}\n{}",
                previewed(params, true)?,
                repositories(params)?
            ));
            args
        }
        "services" => list(&["services", "list", "--json"]),
        "restart" => {
            output = Output::Text;
            let names = strings(params, "services")?;
            if names.is_empty() || !names.iter().all(|n| valid_service(n)) {
                return Err("Choose services by their .service names".into());
            }
            let mut args = list(&["services", "restart"]);
            args.extend(names);
            args
        }
        "fixes" => list(&["fix", "list", "--json"]),
        "fix-apply" => {
            let fix = choice(params, "fix", &FIXES)?;
            list(&["fix", "apply", fix, "--json"])
        }
        "fix-confirm" => {
            output = Output::Text;
            urgent = true;
            vec!["fix".into(), "confirm".into(), id(params)?]
        }
        "fix-rollback" => {
            output = Output::Text;
            urgent = true;
            vec!["fix".into(), "rollback".into(), id(params)?]
        }
        "history" => list(&["history", "--json"]),
        "plan" => {
            let profile = choice(params, "profile", &PROFILES)?;
            list(&["plan", profile, "--json"])
        }
        "measure" => {
            output = Output::Text;
            minutes = 30;
            // Every test that is available, as in the TUI wizard.
            let mut args = list(&["bench"]);
            if params["after"] == true {
                args.push("--after".into());
            }
            args
        }
        "compare" => list(&["report", "--format", "json"]),
        "apply" => {
            let profile = choice(params, "profile", &PROFILES)?;
            let mut args = list(&["apply", profile, "--json"]);
            for word in &words {
                args.extend(["--consent".to_owned(), (*word).to_owned()]);
            }
            // The plan on the server must still be the one that was shown.
            let pins = strings(params, "pins")?;
            if pins.is_empty() {
                return Err("Review the plan first".into());
            }
            for pin in pins {
                if pin.len() > 300 || pin.chars().any(char::is_control) {
                    return Err("Unexpected plan line".into());
                }
                args.extend(["--expect".to_owned(), pin]);
            }
            args
        }
        "net-confirm" => {
            output = Output::Text;
            urgent = true;
            vec!["confirm".into(), id(params)?]
        }
        "rollback" => {
            output = Output::Text;
            urgent = true;
            vec!["rollback".into(), id(params)?]
        }
        "report" => {
            output = Output::Report;
            let profile = choice(params, "profile", &PROFILES)?;
            list(&["report", "--full", "--profile", profile])
        }
        "latency" => {
            output = Output::Text;
            list(&["latency"])
        }
        "node" => {
            output = Output::Text;
            list(&["node"])
        }
        _ => return Err("unknown action".into()),
    };
    // `ht apply` takes its words as arguments; the others ask on standard input.
    let words = match action {
        "upgrade" | "install" | "remove" | "restart" | "fix-apply" | "fix-confirm" | "measure"
        | "docker-start" | "docker-stop" | "docker-restart" | "docker-remove" | "clean"
        | "firewall" | "delete" | "rotate-add" | "rotate-remove" | "cis-fix" | "cis-undo"
        | "backup-setup" | "backup-off" | "backup-restore" | "backup-delete" | "swap-create"
        | "swap-remove" | "wg-setup" | "wg-add" | "wg-remove" | "wg-off" | "trend-on"
        | "trend-off" | "drift-save" | "autoupd-on" | "autoupd-off" | "kernel-build"
        | "kernel-install" | "kernel-trial" | "kernel-baseline" | "kernel-measure"
        | "kernel-decide" | "kernel-revert" | "kernel-remove" | "svc-start" | "svc-stop"
        | "svc-restart" | "svc-enable" | "svc-disable" | "account-add" | "account-key"
        | "account-group" | "account-remove" | "account-key-remove" | "account-lock"
        | "account-perms" | "repo-keys" | "file-put" | "file-mkdir" | "file-move" | "file-copy"
        | "file-delete" | "file-mode" | "file-owner" | "alerts-set" | "alerts-off"
        | "proc-stop" | "timer-run" | "exec" | "timer-on" | "timer-off" | "job-add"
        | "job-remove" | "compose-save" | "compose-apply" | "compose-update"
        | "compose-restart" | "compose-back" | "cert-renew" | "site-add" | "site-remove"
        | "reboot" => words,
        _ => Vec::new(),
    };
    Ok(Step {
        args,
        expect,
        words,
        output,
        timeout: Duration::from_secs(minutes * 60),
        urgent,
        progress,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn consent(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    /// A change answers in words, not in data: reading it as data reports a success as a
    /// failure.
    #[test]
    fn changes_are_read_as_text() {
        for (action, params) in [
            ("clean", json!({"what":["apt-cache"]})),
            ("delete", json!({"path":"/srv/a"})),
            (
                "firewall",
                json!({"action":"allow","port":80,"proto":"tcp"}),
            ),
            ("docker-remove", json!({"name":"web"})),
            ("repo-keys", json!({})),
            ("file-mkdir", json!({"path":"/srv/a"})),
        ] {
            let words = required_words(action, &params);
            let step = build(action, &params, &consent(&words)).unwrap();
            assert!(step.output == Output::Text, "{action}");
        }
    }

    #[test]
    fn every_change_needs_its_typed_word() {
        for (action, params) in [
            (
                "upgrade",
                json!({"mode":"all","plan":[{"name":"curl","old":"1","new":"2"}]}),
            ),
            (
                "install",
                json!({"names":["mc"],"repositories":[],"plan":[{"name":"mc","old":"","new":"4"}]}),
            ),
            ("restart", json!({"services":["nginx.service"]})),
            ("fix-apply", json!({"fix":"firewall-ufw"})),
            ("fix-confirm", json!({"id":"1-2"})),
            ("fix-rollback", json!({"id":"1-2"})),
            ("rollback", json!({"id":"1-2"})),
            ("net-confirm", json!({"id":"1-2"})),
            ("measure", json!({})),
            ("apply", json!({"profile":"web","pins":["a 1 -> 2"]})),
        ] {
            assert!(build(action, &params, &[]).is_err(), "{action}");
            assert!(
                build(action, &params, &consent(&["yes"])).is_err(),
                "{action}"
            );
            let words = required_words(action, &params);
            assert!(build(action, &params, &consent(&words)).is_ok(), "{action}");
        }
        let password = json!({"fix":"ssh-password-off"});
        assert!(build("fix-apply", &password, &consent(&["APPLY"])).is_err());
        let step = build("fix-apply", &password, &consent(&["APPLY", "KEY LOGIN OK"])).unwrap();
        assert_eq!(step.words, ["APPLY", "KEY LOGIN OK"]);
        let reboot = json!({"profile":"web","pins":["a 1 -> 2"],"reboot":true});
        assert!(build("apply", &reboot, &consent(&["APPLY"])).is_err());
    }

    #[test]
    fn programs_are_removed_only_as_previewed_and_after_the_word() {
        let params = json!({
            "names": ["nginx"],
            "plan": [{"name":"nginx","old":"1.24.0-2","new":""},{"name":"nginx-common","old":"1.24.0-2","new":""}],
        });
        assert!(build("remove", &params, &[]).is_err());
        let step = build("remove", &params, &consent(&["REMOVE"])).unwrap();
        assert_eq!(step.args[..3], ["programs", "remove", "--expect-stdin"]);
        assert_eq!(step.words, ["REMOVE"]);
        assert_eq!(
            step.expect.as_deref(),
            Some(r#"[["nginx","1.24.0-2",""],["nginx-common","1.24.0-2",""]]"#)
        );
        let none = json!({"names": ["nginx"]});
        assert!(build("remove", &none, &consent(&["REMOVE"])).is_err());
    }

    #[test]
    fn a_container_is_changed_only_by_a_plain_name_and_after_its_word() {
        let web = json!({"name": "web-1"});
        for (action, word) in [
            ("docker-start", "START"),
            ("docker-stop", "STOP"),
            ("docker-restart", "RESTART"),
        ] {
            assert!(
                build(action, &web, &[]).is_err(),
                "{action} without the word"
            );
            assert!(build(action, &web, &consent(&["RESTART"])).is_ok() == (word == "RESTART"));
            let step = build(action, &web, &consent(&[word])).unwrap();
            assert_eq!(step.args.last().map(String::as_str), Some("web-1"));
            assert_eq!(step.words, [word]);
        }
        for bad in ["--all", "a b", "x;y", "", "-f", "a/b"] {
            let p = json!({"name": bad});
            assert!(
                build("docker-stop", &p, &consent(&["STOP"])).is_err(),
                "{bad}"
            );
            assert!(build("docker-logs", &p, &[]).is_err(), "{bad}");
        }
        // Reading needs no word.
        assert!(build("docker", &json!({}), &[]).is_ok());
        assert!(build("metrics", &json!({}), &[]).is_ok());
        let logs = build("docker-logs", &json!({"name":"web","tail":99999}), &[]).unwrap();
        assert_eq!(logs.args.last().map(String::as_str), Some("2000"));
    }

    #[test]
    fn network_tools_and_removals_take_only_checked_arguments() {
        let ok = json!({"tool":"dig","target":"example.com","record":"MX"});
        let step = build("nettool", &ok, &[]).unwrap();
        assert_eq!(step.args[..3], ["nettool", "--json", "dig"]);
        for bad in [
            json!({"tool":"rm","target":"x.com"}),
            json!({"tool":"ping","target":"-f"}),
            json!({"tool":"ping","target":"a b"}),
            json!({"tool":"ping","target":"a;b"}),
            json!({"tool":"http","target":"example.com"}),
            json!({"tool":"ping","target":""}),
        ] {
            assert!(build("nettool", &bad, &[]).is_err(), "{bad}");
        }
        let p = json!({"name":"web","volumes":true,"image":true});
        assert!(build("docker-remove", &p, &[]).is_err());
        let step = build("docker-remove", &p, &consent(&["REMOVE"])).unwrap();
        assert!(step.args.contains(&"--volumes".to_owned()));
        assert!(
            build(
                "docker-remove",
                &json!({"name":"--all"}),
                &consent(&["REMOVE"])
            )
            .is_err()
        );
    }

    #[test]
    fn firewall_and_cleanup_take_only_checked_arguments_and_their_word() {
        let rule = json!({"action":"allow","port":8080,"proto":"tcp"});
        assert!(build("firewall", &rule, &[]).is_err());
        let step = build("firewall", &rule, &consent(&["FIREWALL"])).unwrap();
        assert_eq!(step.args, ["firewall", "allow", "8080", "--proto", "tcp"]);
        for bad in [
            json!({"action":"flush","port":80,"proto":"tcp"}),
            json!({"action":"allow","port":0,"proto":"tcp"}),
            json!({"action":"allow","port":70000,"proto":"tcp"}),
            json!({"action":"allow","port":80,"proto":"icmp"}),
        ] {
            assert!(
                build("firewall", &bad, &consent(&["FIREWALL"])).is_err(),
                "{bad}"
            );
        }
        assert!(build("clean", &json!({"what":["journal"]}), &[]).is_err());
        assert!(build("clean", &json!({"what":["journal"]}), &consent(&["CLEAN"])).is_ok());
        assert!(build("clean", &json!({"what":"/"}), &consent(&["CLEAN"])).is_err());
        assert!(
            build("disk", &json!({"folders":true}), &[])
                .unwrap()
                .args
                .contains(&"--folders".to_owned())
        );
    }

    #[test]
    fn the_journal_is_read_with_checked_words_only() {
        let ok = json!({"priority":"err","since":"1h","lines":50,"unit":"nginx.service"});
        let step = build("logs", &ok, &[]).unwrap();
        assert_eq!(step.args[..2], ["logs", "--json"]);
        assert_eq!(step.args.last().map(String::as_str), Some("nginx.service"));
        for bad in [
            json!({"priority":"debug","since":"1h"}),
            json!({"priority":"err","since":"forever"}),
            json!({"priority":"err","since":"1h","unit":"--all"}),
            json!({"priority":"err","since":"1h","unit":"a b"}),
        ] {
            assert!(build("logs", &bad, &[]).is_err(), "{bad}");
        }
    }

    #[test]
    fn programs_are_installed_only_as_previewed() {
        let ok = consent(&["INSTALL"]);
        let good = json!({
            "names": ["terraform", "aws-cli"],
            "plan": [{"name":"terraform","old":"","new":"(latest)"},{"name":"aws-cli","old":"","new":"(latest)"}],
            "repositories": ["https://apt.releases.hashicorp.com {codename} main https://x/gpg"],
        });
        let step = build("install", &good, &ok).unwrap();
        assert_eq!(
            step.args,
            [
                "programs",
                "install",
                "--expect-stdin",
                "--progress",
                "terraform",
                "aws-cli"
            ]
        );
        assert_eq!(step.words, ["INSTALL"]);
        assert!(step.progress);
        let expect = step.expect.unwrap();
        let lines: Vec<&str> = expect.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with(r#"[["terraform","","(latest)"]"#));
        assert!(lines[1].starts_with(r#"["https://apt.releases"#));
        for (key, bad) in [
            ("names", json!([])),
            ("names", json!(["--purge"])),
            ("names", json!(["mc; reboot"])),
            ("plan", json!([])),
            ("plan", json!([{"name":"mc","old":"","new":"(evil)"}])),
            ("repositories", json!(["a\nINSTALL"])),
            ("repositories", json!(null)),
        ] {
            let mut params = good.clone();
            params[key] = bad;
            assert!(build("install", &params, &ok).is_err(), "{params}");
        }
        // An upgrade always knows the versions.
        let latest = json!({"mode":"all","plan":[{"name":"mc","old":"","new":"(latest)"}]});
        assert!(build("upgrade", &latest, &consent(&["UPGRADE"])).is_err());
    }

    #[test]
    fn values_from_the_page_are_checked() {
        let ok = consent(&["UPGRADE", "RESTART", "ROLLBACK", "APPLY"]);
        for (action, params) in [
            ("upgrade", json!({"mode":"selected","packages":["--purge"]})),
            (
                "upgrade",
                json!({"mode":"selected","packages":["a; reboot"]}),
            ),
            ("upgrade", json!({"mode":"selected","packages":[]})),
            ("upgrade", json!({"mode":"everything"})),
            ("restart", json!({"services":["-x.service"]})),
            ("restart", json!({"services":["a b.service"]})),
            ("rollback", json!({"id":"latest; reboot"})),
            ("rollback", json!({"id":"-1"})),
            ("fix-apply", json!({"fix":"--help"})),
            ("plan", json!({"profile":"../etc"})),
            ("apply", json!({"profile":"web","pins":[]})),
            ("diagnose", json!({"peer":"x;y:1"})),
            ("shell", json!({})),
        ] {
            assert!(build(action, &params, &ok).is_err(), "{action} {params}");
        }
        // Without the previewed list, or with a doubtful one, nothing is upgraded.
        for plan in [
            json!(null),
            json!([]),
            json!([{"name":"curl","old":"1","new":""}]),
            json!([{"name":"curl","old":"1","new":"2\nUPGRADE"}]),
            json!([{"name":"-y","old":"1","new":"2"}]),
        ] {
            for mode in ["all", "security"] {
                let params = json!({"mode":mode,"plan":plan});
                assert!(build("upgrade", &params, &ok).is_err(), "{params}");
            }
        }
        let step = build(
            "upgrade",
            &json!({"mode":"selected","packages":["curl","libc6:arm64"],
                "plan":[{"name":"curl","old":"8.5.0-2ubuntu10","new":"1:8.5.0~bpo+1"}]}),
            &ok,
        )
        .unwrap();
        assert_eq!(
            step.args,
            [
                "updates",
                "apply",
                "--expect-stdin",
                "--progress",
                "--package",
                "curl",
                "--package",
                "libc6:arm64"
            ]
        );
        assert_eq!(
            step.expect.as_deref(),
            Some(r#"[["curl","8.5.0-2ubuntu10","1:8.5.0~bpo+1"]]"#)
        );
    }
}
