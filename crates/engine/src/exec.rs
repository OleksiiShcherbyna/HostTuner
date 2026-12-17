//! Runs one command a person typed, as root, and returns what it printed. Used by the window to
//! run the same command on every ticked server; each run asks for the word RUN first.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(240);
/// What is kept of the output: the end of it, where the result usually is.
const KEEP: usize = 16 * 1024;

#[derive(Deserialize)]
struct Request {
    command: String,
}

/// The end of `text` that fits in `KEEP` bytes, cut at a character.
fn tail(text: &str) -> &str {
    if text.len() <= KEEP {
        return text;
    }
    let mut at = text.len() - KEEP;
    while !text.is_char_boundary(at) {
        at += 1;
    }
    &text[at..]
}

/// `{"command":"uptime"}` on one line.
pub fn run(json: &str) -> Result<String> {
    let request: Request =
        serde_json::from_str(json.trim()).context("The command could not be read")?;
    let command = request.command.trim();
    ensure!(!command.is_empty(), "Write a command to run");
    ensure!(command.len() <= 4000, "The command is too long");
    ensure!(!command.contains('\0'), "The command has a zero byte in it");

    // Both streams into one pipe, so that the lines stay in the order they were written.
    let (reader, writer) = std::io::pipe().context("no pipe")?;
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .env("LC_ALL", "C.UTF-8")
        .spawn()
        .context("sh could not be started")?;
    // The pipe's last writer is the child: reading ends when it does.
    let collector = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut reader = reader;
        let mut chunk = [0u8; 8192];
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..n]);
            // Far more than is kept: the front is dropped as it goes.
            if bytes.len() > KEEP * 4 {
                bytes.drain(..bytes.len() - KEEP * 2);
            }
        }
        bytes
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() > LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let bytes = collector.join().unwrap_or_default();
    let output = String::from_utf8_lossy(&bytes).into_owned();
    let mut text = tail(output.trim_end()).to_owned();
    if !text.is_empty() {
        text.push('\n');
    }
    match status {
        Some(s) if s.success() => text.push_str("Done: exit status 0."),
        Some(s) => text.push_str(&format!(
            "Finished with exit status {}.",
            s.code()
                .map_or_else(|| "(a signal)".to_owned(), |c| c.to_string())
        )),
        None => text.push_str("Stopped: it ran longer than four minutes."),
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_and_status_come_back() {
        let out = run(r#"{"command":"echo one; echo two >&2; exit 3"}"#).unwrap();
        assert_eq!(out, "one\ntwo\nFinished with exit status 3.");
        assert!(
            run(r#"{"command":"printf ok"}"#)
                .unwrap()
                .ends_with("ok\nDone: exit status 0.")
        );
    }

    #[test]
    fn bad_requests_are_refused() {
        assert!(run("not json").is_err());
        assert!(run(r#"{"command":"   "}"#).is_err());
    }

    #[test]
    fn a_long_output_keeps_its_end() {
        let out = run(r#"{"command":"seq 1 100000"}"#).unwrap();
        assert!(out.contains("100000\nDone"));
        assert!(out.len() < KEEP + 100);
    }
}
