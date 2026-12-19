//! Also: release, sign, verify, linux, mac, install-mac, screens (see dist.rs).
//! `cargo xtask vm <distro> [mode]` - end-to-end tests in disposable QEMU guests.
//! Modes: smoke (default), release, fix, kernel, run, profiles, node, tui, bench, show.
mod art;
mod dist;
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
            "smoke" | "maintain" | "totp" | "release" | "fix" | "fix-extra" | "kernel" | "run"
            | "profiles" | "node" | "tui" | "bench" | "show" | "watch" | "drift" => {
                scenarios::run(distro, mode)
            }
            other => bail!("unknown mode `{other}`"),
        },
        ["release"] => dist::release(),
        ["sign", key] => dist::sign("sign", key),
        ["verify", key] => dist::sign("verify", key),
        ["linux"] => dist::linux(),
        ["mac"] => dist::mac(),
        ["install-mac"] => dist::install_mac(),
        ["screens", tabs @ ..] => {
            dist::screens(&tabs.iter().map(|t| t.to_string()).collect::<Vec<_>>())
        }
        ["icon"] => icon::draw(),
        ["art"] => art::draw(),
        _ => bail!(
            "usage: cargo xtask release | sign KEY | verify PUBKEY | linux | mac | install-mac | screens [tab..] | icon | art | cargo xtask vm <ubuntu-24.04|ubuntu-26.04|ubuntu-26.10|ubuntu-27.04|debian-13> [smoke|release|fix|maintain|kernel|run|profiles|bench|node|tui|show]"
        ),
    }
}
