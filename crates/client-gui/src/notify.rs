//! A notification of the operating system, best effort: on a Mac through `osascript`, with the
//! words passed as arguments so that no text of a server can become a script.
use std::process::{Command, Stdio};

pub fn system(title: &str, body: &str) {
    let result = if cfg!(target_os = "macos") {
        Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 1 of argv) with title (item 2 of argv)",
                "-e",
                "end run",
                body,
                title,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    } else {
        Command::new("notify-send")
            .args(["--", title, body])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    if let Ok(mut child) = result {
        // Reaped in the background; the window does not wait for it.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}
