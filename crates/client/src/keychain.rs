//! Server passwords kept between starts, only in the system's own password store: the login
//! keychain on a Mac, the Secret Service (`secret-tool`) on Linux. Never in a file of ours.
//! Where there is no such store, passwords are asked for again, as before.
use std::{
    io::Write,
    process::{Command, Stdio},
};

const SERVICE: &str = "com.hosttuner.servers";
/// What it was called before; passwords kept then are still found, and moved on first use.
const OLD_SERVICE: &str = "com.tunewright.servers";

/// Values are kept as hex, so no character can change the meaning of a command.
fn encode(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn decode(hex: &str) -> Option<String> {
    let hex = hex.trim();
    if hex.is_empty() || !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// An account name that is safe on a command line.
fn account(key: &str) -> String {
    encode(key)
}

fn feed(program: &str, args: &[&str], input: &str) -> bool {
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut s| s.write_all(input.as_bytes()).is_ok());
    child.wait().is_ok_and(|s| s.success()) && written
}

fn ask(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| decode(&String::from_utf8_lossy(&out.stdout)))?
}

/// Whether it was kept.
pub fn store(key: &str, secret: &str) -> bool {
    let (account, value) = (account(key), encode(secret));
    if cfg!(target_os = "macos") {
        // Given on standard input, so it is not seen in the list of processes.
        let line = format!("add-generic-password -U -s {SERVICE} -a {account} -w {value}\n");
        feed("security", &["-i"], &line)
    } else {
        let args = [
            "store",
            "--label=HostTuner",
            "service",
            SERVICE,
            "account",
            &account,
        ];
        feed("secret-tool", &args, &value)
    }
}

fn lookup(service: &str, account: &str) -> Option<String> {
    if cfg!(target_os = "macos") {
        ask(
            "security",
            &["find-generic-password", "-s", service, "-a", account, "-w"],
        )
    } else {
        ask(
            "secret-tool",
            &["lookup", "service", service, "account", account],
        )
    }
}

fn remove(service: &str, account: &str) {
    let _ = if cfg!(target_os = "macos") {
        ask(
            "security",
            &["delete-generic-password", "-s", service, "-a", account],
        )
    } else {
        ask(
            "secret-tool",
            &["clear", "service", service, "account", account],
        )
    };
}

/// The password kept for `key`. One kept under the former name is moved to the new one.
pub fn load(key: &str) -> Option<String> {
    let account = account(key);
    if let Some(found) = lookup(SERVICE, &account) {
        return Some(found);
    }
    let old = lookup(OLD_SERVICE, &account)?;
    if store(key, &old) {
        remove(OLD_SERVICE, &account);
    }
    Some(old)
}

pub fn delete(key: &str) {
    let account = account(key);
    remove(SERVICE, &account);
    remove(OLD_SERVICE, &account);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_password_survives_the_encoding() {
        for text in ["p w", "-x\"'\\", "пароль"] {
            assert_eq!(decode(&encode(text)).as_deref(), Some(text));
        }
        assert_eq!(decode(""), None);
        assert_eq!(decode("zz"), None);
    }
}
