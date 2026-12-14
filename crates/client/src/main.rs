//! `twc`: a local web interface that drives Tunewright on servers over the system `ssh`.
mod actions;
mod report;
mod server;
mod ssh;
mod state;

use std::{path::PathBuf, process::Command, sync::Arc};

const USAGE: &str = "twc — Tunewright client\n\n\
Usage: twc [--bin-dir DIR] [--port N] [--no-browser]\n\n\
  --bin-dir DIR   directory with the Linux binaries tw-*-{x86_64,aarch64}-linux-musl\n\
  --port N        local port (default: a random free one)\n\
  --no-browser    only print the address\n";

fn main() {
    // ssh starts this same program to ask for a password; see `ssh::askpass`.
    if std::env::var_os(ssh::ASKPASS_MARK).is_some() {
        std::process::exit(ssh::askpass());
    }
    if let Err(error) = run() {
        eprintln!("twc: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // Only from the command line: the page cannot choose which programs are copied to servers.
    let mut bin_dir: Option<PathBuf> = None;
    let mut port = 0u16;
    let mut browser = true;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bin-dir" => bin_dir = Some(args.next().ok_or("--bin-dir needs a path")?.into()),
            "--port" => {
                port = args
                    .next()
                    .and_then(|p| p.parse().ok())
                    .ok_or("--port needs a number")?;
            }
            "--no-browser" => browser = false,
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("twc {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            // macOS adds a process serial number when an app is opened from Finder.
            other if other.starts_with("-psn_") => {}
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    let config_dir = state::config_dir();
    let app = Arc::new(state::App::new(config_dir.clone(), bin_dir));
    let server = server::Server::bind(port, app)?;
    let url = server.first_url();
    let opened = browser
        && server
            .redirect_file(&config_dir)
            .and_then(|file| open_browser(&file))
            .is_ok();
    if opened {
        println!("Tunewright is running. If no page opened, open this address (it works once):");
    } else {
        println!("Tunewright is running. Open this address (it works once):");
    }
    println!("  {url}\nPress Ctrl+C or use the Quit button to stop.");
    server.run()
}

/// Opens a file, never the address itself: command lines are visible to other users.
fn open_browser(file: &std::path::Path) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new("xdg-open")
    };
    let mut child = command
        .arg(file)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Random bytes from the operating system as hexadecimal text.
pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    // Without randomness the access token would be guessable, so there is nothing to fall back to.
    getrandom::fill(&mut buffer).expect("the operating system gave no random numbers");
    buffer.iter().map(|b| format!("{b:02x}")).collect()
}
