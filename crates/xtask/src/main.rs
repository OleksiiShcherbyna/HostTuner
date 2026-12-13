//! `cargo xtask vm <distro> [mode]` - end-to-end tests in disposable QEMU guests.
//! Modes written in Rust: smoke (default), release, fix, kernel. The other modes are still
//! shell scripts and are started through tests/quick-vm.sh until they are ported.
mod scenarios;
mod vm;

use anyhow::{Result, bail};
use std::process::Command;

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
            "smoke" | "release" | "fix" | "kernel" => scenarios::run(distro, mode),
            "run" | "profiles" | "bench" | "node" | "show" => {
                let status = Command::new("tests/quick-vm.sh")
                    .args([*distro, *mode])
                    .status()?;
                if status.success() {
                    Ok(())
                } else {
                    bail!("tests/quick-vm.sh {distro} {mode} failed")
                }
            }
            other => bail!("unknown mode `{other}`"),
        },
        _ => bail!(
            "usage: cargo xtask vm <ubuntu-24.04|debian-13> [smoke|release|fix|kernel|run|profiles|bench|node|show]"
        ),
    }
}
