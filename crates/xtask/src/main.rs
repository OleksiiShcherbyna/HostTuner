//! `cargo xtask vm <distro> [mode]` - end-to-end tests in disposable QEMU guests.
//! Modes: smoke (default), release, fix, kernel, run, profiles, node, tui, bench, show.
mod art;
mod icon;
mod pty;
mod scenarios;
mod vm;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["vm", distro] => scenarios::run(distro, "smoke"),
        ["vm", distro, mode] => match *mode {
            "smoke" | "release" | "fix" | "fix-extra" | "kernel" | "run" | "profiles" | "node"
            | "tui" | "bench" | "show" => scenarios::run(distro, mode),
            other => bail!("unknown mode `{other}`"),
        },
        ["icon"] => icon::draw(),
        ["art"] => art::draw(),
        _ => bail!(
            "usage: cargo xtask icon | cargo xtask art | cargo xtask vm <ubuntu-24.04|debian-13> [smoke|release|fix|kernel|run|profiles|bench|node|tui|show]"
        ),
    }
}
