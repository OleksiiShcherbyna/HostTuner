//! Building, packaging and signing: what used to be shell scripts, in Rust, so that it runs the
//! same way everywhere and fails with a message rather than a half-finished file.
//!   cargo xtask release                     static ht for both Linux CPUs + dist/SHA256SUMS
//!   cargo xtask sign KEY | verify PUBKEY    SSH signature over dist/SHA256SUMS
//!   cargo xtask linux                       the Linux window as one archive
//!   cargo xtask mac | install-mac           HostTuner.app (+ .dmg) / build it and put it in /Applications
//!   cargo xtask screens [tab ...]           pictures of the window, taken in a container
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const TARGETS: [&str; 2] = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];
const SIGN_NAMESPACE: &str = "tunewright-release";

fn root() -> Result<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    Ok(dir
        .parent()
        .and_then(Path::parent)
        .context("no repository root")?
        .to_owned())
}

/// Runs a program in `dir`; a non-zero exit is an error that names the command.
fn run(dir: &Path, program: &str, args: &[&str], env: &[(&str, String)]) -> Result<()> {
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .status()
        .with_context(|| format!("cannot start `{program}`"))?;
    ensure!(status.success(), "`{program} {}` failed", args.join(" "));
    Ok(())
}

fn output(dir: &Path, program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("cannot start `{program}`"))?;
    ensure!(
        out.status.success(),
        "`{program} {}` failed",
        args.join(" ")
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The version of a package of the workspace (`cargo pkgid` ends in `#1.2.3`).
fn version(root: &Path, package: &str) -> Result<String> {
    let id = output(root, "cargo", &["pkgid", "-p", package])?;
    Ok(id.rsplit(['#', '@']).next().unwrap_or_default().to_owned())
}

fn have(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

fn sha256(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Writes `<hash>  <name>` lines for the files, in the format `sha256sum -c` reads.
fn write_sums(dist: &Path, names: &[String], file: &str) -> Result<()> {
    let mut text = String::new();
    for name in names {
        text += &format!("{}  {name}\n", sha256(&dist.join(name))?);
    }
    fs::write(dist.join(file), text)?;
    Ok(())
}

/// Checks every line of a sums file against the files beside it.
fn check_sums(dist: &Path, file: &str) -> Result<()> {
    let text = fs::read_to_string(dist.join(file))?;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let (hash, name) = line.split_once("  ").context("bad line in the sums file")?;
        let now = sha256(&dist.join(name))?;
        ensure!(now == hash, "{name}: the hash does not match");
        println!("{name}: OK");
    }
    Ok(())
}

fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    // htc refuses binaries in a directory that others can write to.
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn tui_name(version: &str, arch: &str) -> String {
    format!("HostTuner-{version}-linux-TUI-{arch}")
}

/// Static `ht` for both architectures into `dist/`, with one checksum file.
pub fn release() -> Result<()> {
    let root = root()?;
    let version = version(&root, "ht")?;
    let dist = root.join("dist");
    private_dir(&dist)?;
    let _ = fs::remove_file(dist.join("SHA256SUMS"));
    let mut names = Vec::new();
    for target in TARGETS {
        let arch = target.split('-').next().unwrap_or_default();
        let _ = Command::new("rustup")
            .args(["target", "add", target])
            .output();
        let flags = format!(
            "{} -C linker=rust-lld",
            std::env::var("RUSTFLAGS").unwrap_or_default()
        );
        run(
            &root,
            "cargo",
            &[
                "build",
                "--release",
                "--locked",
                "-p",
                "ht",
                "--target",
                target,
            ],
            &[("RUSTFLAGS", flags)],
        )?;
        let name = tui_name(&version, arch);
        let built = root.join("target").join(target).join("release/ht");
        fs::copy(&built, dist.join(&name)).with_context(|| format!("no {}", built.display()))?;
        fs::set_permissions(dist.join(&name), fs::Permissions::from_mode(0o755))?;
        // A static file has no interpreter; `file` says so, and a dynamic one would not run on a bare server.
        if have("file") {
            let kind = output(&root, "file", &[&format!("dist/{name}")])?;
            ensure!(kind.contains("static"), "not static: {name}");
        }
        println!("dist/{name}");
        names.push(name);
    }
    write_sums(&dist, &names, "SHA256SUMS")?;
    check_sums(&dist, "SHA256SUMS")
}

/// `sign KEY` writes dist/SHA256SUMS.sig; `verify PUBKEY` checks it and the hashes.
pub fn sign(mode: &str, key: &str) -> Result<()> {
    let root = root()?;
    let dist = root.join("dist");
    let sums = dist.join("SHA256SUMS");
    match mode {
        "sign" => {
            ensure!(sums.exists(), "run `cargo xtask release` first");
            let _ = fs::remove_file(dist.join("SHA256SUMS.sig"));
            run(
                &root,
                "ssh-keygen",
                &[
                    "-Y",
                    "sign",
                    "-f",
                    key,
                    "-n",
                    SIGN_NAMESPACE,
                    "dist/SHA256SUMS",
                ],
                &[],
            )?;
            println!("wrote dist/SHA256SUMS.sig");
            Ok(())
        }
        "verify" => {
            let public = fs::read_to_string(key).with_context(|| format!("cannot read {key}"))?;
            let fields: Vec<&str> = public.split_whitespace().take(2).collect();
            ensure!(fields.len() == 2, "{key} is not a public key");
            let allowed = std::env::temp_dir().join(format!("tw-allowed-{}", std::process::id()));
            fs::write(
                &allowed,
                format!("release@tunewright {} {}\n", fields[0], fields[1]),
            )?;
            let status = Command::new("ssh-keygen")
                .args(["-Y", "verify", "-f"])
                .arg(&allowed)
                .args(["-I", "release@tunewright", "-n", SIGN_NAMESPACE, "-s"])
                .arg(dist.join("SHA256SUMS.sig"))
                .stdin(fs::File::open(&sums)?)
                .status();
            let _ = fs::remove_file(&allowed);
            ensure!(status?.success(), "the signature does not match");
            check_sums(&dist, "SHA256SUMS")
        }
        other => bail!("unknown mode `{other}` (sign or verify)"),
    }
}

/// The Linux window with the two server binaries beside it, as one archive.
pub fn linux() -> Result<()> {
    let root = root()?;
    let version = version(&root, "tw-client")?;
    if std::env::var_os("TW_READY").is_none() {
        release()?;
    }
    run(
        &root,
        "rustup",
        &["toolchain", "install", "beta", "--profile", "minimal"],
        &[],
    )?;
    run(
        &root.join("crates/client-gui"),
        "cargo",
        &["+beta", "build", "--release", "--locked"],
        &[],
    )?;
    let name = format!("HostTuner-{version}-linux-GUI-x86_64");
    let stage = std::env::temp_dir().join(format!("tw-linux-{}", std::process::id()));
    let _ = fs::remove_dir_all(&stage);
    let folder = stage.join(&name);
    fs::create_dir_all(&folder)?;
    let target = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("crates/client-gui/target"));
    let copy = |from: PathBuf, to: &str| -> Result<()> {
        let to = folder.join(to);
        fs::copy(&from, &to).with_context(|| format!("no {}", from.display()))?;
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755))?;
        Ok(())
    };
    copy(target.join("release/htc"), "htc")?;
    for arch in ["x86_64", "aarch64"] {
        copy(
            root.join("dist").join(tui_name(&version, arch)),
            &tui_name(&version, arch),
        )?;
    }
    fs::write(
        folder.join("README.txt"),
        format!(
            "HostTuner {version}, the window for Linux (x86-64; Ubuntu 24.04, Debian 13 or newer).\n\
             Run ./htc from this folder. It needs a graphical desktop with Vulkan and the system ssh.\n\
             The two *-linux-TUI-* files are copied to the servers; keep them beside htc.\n"
        ),
    )?;
    let archive = format!("{name}.tar.gz");
    run(
        &root,
        "tar",
        &[
            "-C",
            stage.to_str().unwrap_or_default(),
            "-czf",
            &format!("dist/{archive}"),
            &name,
        ],
        &[],
    )?;
    let _ = fs::remove_dir_all(&stage);
    write_sums(
        &root.join("dist"),
        std::slice::from_ref(&archive),
        &format!("{archive}.sha256"),
    )?;
    println!("dist/{archive}");
    Ok(())
}

fn plist(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>HostTuner</string>
  <key>CFBundleIdentifier</key><string>io.github.hosttuner.client</string>
  <key>CFBundleExecutable</key><string>htc</string>
  <key>CFBundleIconFile</key><string>HostTuner</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundleVersion</key><string>{version}</string>
  <key>NSLocalNetworkUsageDescription</key><string>HostTuner connects over SSH to the servers you add, including those in your local network.</string>
</dict>
</plist>
"#
    )
}

/// The newest file matching `HostTuner-*-linux-TUI-<arch>` in `dir`.
fn newest_tui(dir: &Path, arch: &str) -> Option<PathBuf> {
    let suffix = format!("-linux-TUI-{arch}");
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("HostTuner-") && n.ends_with(&suffix)
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// HostTuner.app and its disk image, built on a Mac.
pub fn mac() -> Result<()> {
    ensure!(cfg!(target_os = "macos"), "Run this on a Mac.");
    ensure!(
        have("rustup"),
        "Install Rust first: https://rustup.rs  (then open a new Terminal window)"
    );
    ensure!(
        have("cc"),
        "Install Xcode command line tools first: xcode-select --install"
    );
    let root = root()?;
    let version = version(&root, "tw-client")?;
    let ready = std::env::var("DIST").ok().map(PathBuf::from);
    let dist = ready.clone().unwrap_or_else(|| root.join("dist"));
    private_dir(&dist)?;
    private_dir(&root.join("dist"))?;
    for target in TARGETS {
        let arch = target.split('-').next().unwrap_or_default();
        // Ready files of your own are used as they are. Otherwise ht is built every time: the
        // version does not change between builds, so an old file would be taken for the new one.
        if ready.is_some() && newest_tui(&dist, arch).is_some() {
            continue;
        }
        println!("Building ht for Linux {arch}");
        run(&root, "rustup", &["target", "add", target], &[])?;
        let flags = format!(
            "{} -C linker=rust-lld",
            std::env::var("RUSTFLAGS").unwrap_or_default()
        );
        run(
            &root,
            "cargo",
            &[
                "build",
                "--release",
                "--locked",
                "-p",
                "ht",
                "--target",
                target,
            ],
            &[("RUSTFLAGS", flags)],
        )?;
        while let Some(old) = newest_tui(&dist, arch) {
            fs::remove_file(old)?;
        }
        let built = std::env::var("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| root.join("target"))
            .join(target)
            .join("release/ht");
        fs::copy(built, dist.join(tui_name(&version, arch)))?;
    }
    // The window is its own workspace: GPUI needs a newer Rust than the server tools.
    let installed = Command::new("rustup")
        .args([
            "toolchain",
            "install",
            "beta",
            "--profile",
            "minimal",
            "--no-self-update",
        ])
        .status()
        .is_ok_and(|s| s.success())
        || Command::new("rustup")
            .args(["run", "beta", "rustc", "--version"])
            .output()
            .is_ok_and(|o| o.status.success());
    ensure!(
        installed,
        "The beta toolchain is missing and could not be downloaded; check the connection and run again."
    );
    let gui = root.join("crates/client-gui");
    run(
        &gui,
        "cargo",
        &["+beta", "build", "--release", "--locked"],
        &[],
    )?;
    let gui_target = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| gui.join("target"));

    let app = root.join("dist/HostTuner.app");
    let _ = fs::remove_dir_all(&app);
    fs::create_dir_all(app.join("Contents/MacOS"))?;
    fs::create_dir_all(app.join("Contents/Resources"))?;
    let exe = app.join("Contents/MacOS/htc");
    fs::copy(gui_target.join("release/htc"), &exe)?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    for arch in ["x86_64", "aarch64"] {
        let file = newest_tui(&dist, arch).with_context(|| format!("no ht for {arch}"))?;
        fs::copy(
            &file,
            app.join("Contents/Resources")
                .join(file.file_name().unwrap_or_default()),
        )?;
    }
    // The icon: one 1024 px picture, scaled to every size macOS asks for.
    let icon = root.join("packaging/macos/icon/icon-1024.png");
    let set =
        std::env::temp_dir().join(format!("tw-icon-{}/HostTuner.iconset", std::process::id()));
    fs::create_dir_all(&set)?;
    for size in [16u32, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let px = (size * scale).to_string();
            let out = set.join(format!("icon_{size}x{size}{suffix}.png"));
            run(
                &root,
                "sips",
                &[
                    "-z",
                    &px,
                    &px,
                    icon.to_str().unwrap_or_default(),
                    "--out",
                    out.to_str().unwrap_or_default(),
                ],
                &[],
            )?;
        }
    }
    run(
        &root,
        "iconutil",
        &[
            "-c",
            "icns",
            set.to_str().unwrap_or_default(),
            "-o",
            app.join("Contents/Resources/HostTuner.icns")
                .to_str()
                .unwrap_or_default(),
        ],
        &[],
    )?;
    let _ = fs::remove_dir_all(set.parent().unwrap_or(&set));
    fs::write(app.join("Contents/Info.plist"), plist(&version))?;
    // Apple Silicon runs only signed code; a local ad-hoc signature is enough for your own Mac.
    run(
        &root,
        "codesign",
        &[
            "--force",
            "--deep",
            "--sign",
            "-",
            app.to_str().unwrap_or_default(),
        ],
        &[],
    )?;

    let arch = if std::env::consts::ARCH == "aarch64" {
        "arm64"
    } else {
        "x86_64"
    };
    let dmg = root.join(format!("dist/HostTuner-{version}-macos-GUI-{arch}.dmg"));
    let stage = std::env::temp_dir().join(format!("tw-dmg-{}", std::process::id()));
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage)?;
    run(
        &root,
        "cp",
        &[
            "-R",
            app.to_str().unwrap_or_default(),
            stage.to_str().unwrap_or_default(),
        ],
        &[],
    )?;
    std::os::unix::fs::symlink("/Applications", stage.join("Applications"))?;
    let _ = fs::remove_file(&dmg);
    run(
        &root,
        "hdiutil",
        &[
            "create",
            "-volname",
            "HostTuner",
            "-srcfolder",
            stage.to_str().unwrap_or_default(),
            "-ov",
            "-format",
            "UDZO",
            dmg.to_str().unwrap_or_default(),
        ],
        &[],
    )?;
    let _ = fs::remove_dir_all(&stage);
    println!("Ready: {}\nReady: {}", app.display(), dmg.display());
    Ok(())
}

/// Pulls the latest source, builds the app and replaces the one in /Applications.
pub fn install_mac() -> Result<()> {
    let root = root()?;
    // The repository moved with the rename; the old address forwards, but the new one is right.
    let _ = Command::new("git")
        .args([
            "remote",
            "set-url",
            "origin",
            "https://github.com/OleksiiShcherbyna/HostTuner.git",
        ])
        .current_dir(&root)
        .output();
    run(&root, "git", &["pull", "--ff-only"], &[])?;
    // Old builds of the server program: new ones are made, and a stale file must never be taken.
    for entry in fs::read_dir(root.join("dist"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if (name.starts_with("HostTuner-") && name.contains("-linux-TUI-"))
            || name.starts_with("tw-") && name.ends_with("-linux-musl")
        {
            let _ = fs::remove_file(entry.path());
        }
    }
    mac()?;
    // The program is closed first, then the old copies go: HostTuner, and Tunewright from before.
    let _ = Command::new("osascript")
        .args(["-e", "tell application \"HostTuner\" to quit"])
        .output();
    let _ = Command::new("pkill").args(["-x", "htc"]).output();
    let _ = Command::new("pkill").args(["-x", "twc"]).output();
    for old in [
        "/Applications/Tunewright.app",
        "/Applications/HostTuner.app",
    ] {
        let _ = fs::remove_dir_all(old);
    }
    run(
        &root,
        "cp",
        &["-R", "dist/HostTuner.app", "/Applications/"],
        &[],
    )?;
    let _ = Command::new("xattr")
        .args(["-dr", "com.apple.quarantine", "/Applications/HostTuner.app"])
        .output();
    let shown = output(
        &root,
        "/usr/libexec/PlistBuddy",
        &[
            "-c",
            "Print CFBundleShortVersionString",
            "/Applications/HostTuner.app/Contents/Info.plist",
        ],
    )?;
    println!("Installed HostTuner {shown} in /Applications");
    run(&root, "open", &["/Applications/HostTuner.app"], &[])
}

/// Pictures of the window, taken in a container with a screen of its own.
pub fn screens(tabs: &[String]) -> Result<()> {
    let root = root()?;
    let ht = root.join("target/x86_64-unknown-linux-musl/release/ht");
    ensure!(
        ht.exists(),
        "Build ht for musl first (cargo xtask release)."
    );
    run(
        &root,
        "docker",
        &[
            "build",
            "-q",
            "-t",
            "tunewright-screens",
            "packaging/screens",
        ],
        &[],
    )?;
    for dir in ["build", "cargo", "shots"] {
        fs::create_dir_all(root.join("target/screens").join(dir))?;
    }
    let here = root.display().to_string();
    let wait = std::env::var("WAIT").unwrap_or_else(|_| "12".into());
    let mut args: Vec<String> = [
        "run",
        "--rm",
        "--cpus",
        "4",
        "--memory",
        "8g",
        "-v",
        &format!("{here}:/src:ro"),
        "-v",
        &format!("{here}/target/screens/build:/build"),
        "-v",
        &format!("{here}/target/screens/cargo:/opt/cargo/registry"),
        "-v",
        &format!("{here}/target/screens/shots:/shots"),
        "-e",
        &format!("WAIT={wait}"),
        "tunewright-screens",
        "bash",
        "/src/packaging/screens/shoot.sh",
    ]
    .map(String::from)
    .to_vec();
    args.extend(tabs.iter().cloned());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run(&root, "docker", &refs, &[])
}
