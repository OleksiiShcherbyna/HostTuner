//! Disposable QEMU guests for end-to-end tests. Nothing here touches the host system:
//! every test boots a throw-away overlay disk and restores a clean snapshot.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub struct Distro {
    pub name: &'static str,
    url: &'static str,
    image: &'static str,
    sum_tool: &'static str,
    default_port: u16,
}

pub fn distro(name: &str) -> Result<Distro> {
    Ok(match name {
        "ubuntu-24.04" => Distro {
            name: "ubuntu-24.04",
            url: "https://cloud-images.ubuntu.com/noble/current",
            image: "noble-server-cloudimg-amd64.img",
            sum_tool: "sha256sum",
            default_port: 2231,
        },
        "ubuntu-26.04" => Distro {
            name: "ubuntu-26.04",
            url: "https://cloud-images.ubuntu.com/resolute/current",
            image: "resolute-server-cloudimg-amd64.img",
            sum_tool: "sha256sum",
            default_port: 2233,
        },
        "ubuntu-26.10" => Distro {
            name: "ubuntu-26.10",
            url: "https://cloud-images.ubuntu.com/stonking/current",
            image: "stonking-server-cloudimg-amd64.img",
            sum_tool: "sha256sum",
            default_port: 2234,
        },
        // In development until 22 April 2027: tried in CI as an early warning only.
        "ubuntu-27.04" => Distro {
            name: "ubuntu-27.04",
            url: "https://cloud-images.ubuntu.com/tenacious/current",
            image: "tenacious-server-cloudimg-amd64.img",
            sum_tool: "sha256sum",
            default_port: 2235,
        },
        "debian-13" => Distro {
            name: "debian-13",
            url: "https://cloud.debian.org/images/cloud/trixie/latest",
            image: "debian-13-generic-amd64.qcow2",
            sum_tool: "sha512sum",
            default_port: 2232,
        },
        other => bail!(
            "unknown distro `{other}` (ubuntu-24.04, ubuntu-26.04, ubuntu-26.10, ubuntu-27.04 or debian-13)"
        ),
    })
}

/// Result of a command in the guest.
#[derive(Debug, Clone)]
pub struct Out {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    pub fn text(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
    pub fn ok(&self) -> bool {
        self.status == 0
    }
}

pub struct Vm {
    pub distro: Distro,
    dir: PathBuf,
    port: u16,
    /// `None` when attached to a running machine (`TW_VM_ATTACH`) instead of a QEMU child.
    child: Option<Child>,
    _lock: fs::File,
    pub booted: String,
}

/// Marker written by `save_snapshot` in attach mode. It lives in /run, so a reboot clears it,
/// just as the transient services the snapshot would have kept are gone after a reboot.
fn attach_marker(tag: &str) -> String {
    format!("/run/tw-xtask-snapshot-{tag}")
}

fn cache_root() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|| PathBuf::from(".cache"))
        .join("tw-vm")
}

fn run_checked(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("could not run {program}"))?;
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

fn snapshots(disk: &Path) -> Vec<String> {
    Command::new("qemu-img")
        .args(["snapshot", "-l"])
        .arg(disk)
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.split_whitespace().nth(1).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

impl Vm {
    /// Boots the guest. `prefer` names a snapshot to use when it exists (for example `bench`).
    pub fn boot(name: &str, prefer: Option<&str>) -> Result<Vm> {
        let d = distro(name)?;
        let cache = cache_root();
        let dir = cache.join(d.name);
        fs::create_dir_all(&dir)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))?;
        ensure!(
            unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
            "another test is already using the {name} guest"
        );
        if let Ok(port) = std::env::var("TW_VM_ATTACH") {
            return Self::attach(d, dir, lock, &port, prefer);
        }
        let port: u16 = std::env::var("TW_E2E_SSH_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(d.default_port);
        let image = cache.join(d.image);
        if !image.exists() {
            Self::download(&d, &cache, &image)?;
        }
        let ready = dir.join("ready");
        let disk = dir.join("disk.qcow2");
        let mut load: Option<String> = None;
        if !ready.exists() {
            Self::first_time_setup(&d, &dir, &image)?;
        } else {
            let have = snapshots(&disk);
            load = Some(match prefer {
                Some(p) if have.iter().any(|s| s == p) => p.to_owned(),
                _ => "clean".to_owned(),
            });
        }
        let accel = if fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/kvm")
            .is_ok()
        {
            "kvm"
        } else {
            "tcg"
        };
        println!(
            "{} {accel} {}",
            d.name,
            load.as_deref()
                .map(|l| format!("-loadvm {l}"))
                .unwrap_or_default()
        );
        let mut cmd = Command::new("qemu-system-x86_64");
        cmd.args([
            "-machine",
            &format!("accel={accel}"),
            "-cpu",
            "max",
            "-m",
            "1536",
            "-smp",
            "2",
        ])
        .args([
            "-drive",
            &format!("file={},if=virtio,format=qcow2", disk.display()),
        ])
        .args([
            "-drive",
            &format!(
                "file={},if=virtio,format=raw,readonly=on",
                dir.join("seed.iso").display()
            ),
        ])
        .args([
            "-netdev",
            &format!("user,id=n,hostfwd=tcp:127.0.0.1:{port}-:22"),
            "-device",
            "virtio-net-pci,netdev=n",
        ])
        .args(["-display", "none", "-monitor", "none"])
        .args([
            "-qmp",
            &format!("unix:{},server=on,wait=off", dir.join("qmp").display()),
        ])
        .args([
            "-serial",
            &format!("file:{}", dir.join("serial.log").display()),
        ]);
        if let Some(l) = &load {
            cmd.args(["-loadvm", l]);
        }
        let _ = fs::remove_file(dir.join("qmp"));
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .context("could not start qemu-system-x86_64")?;
        let mut vm = Vm {
            distro: d,
            dir: dir.clone(),
            port,
            child: Some(child),
            _lock: lock,
            booted: load.clone().unwrap_or_else(|| "fresh".into()),
        };
        for _ in 0..100 {
            if vm.child.as_mut().unwrap().try_wait()?.is_some() {
                bail!(
                    "qemu exited early; see {}",
                    dir.join("serial.log").display()
                );
            }
            if dir.join("qmp").exists() {
                break;
            }
            sleep(Duration::from_millis(100));
        }
        if !ready.exists() {
            // A first boot under software emulation on a busy host can take well over 15 minutes.
            vm.wait_ssh(360)?;
            vm.run_plain("cloud-init status --wait || test $? = 2")?;
            vm.save_snapshot("clean")?;
            fs::write(&ready, "")?;
        }
        Ok(vm)
    }

    /// Uses a machine that is already running, for hosts where the QEMU x86-64 guest does not
    /// fit (an ARM64 VM, for example): `TW_VM_ATTACH=<ssh port>` on 127.0.0.1, user `twtest`
    /// with passwordless sudo, key in `~/.cache/tw-vm/<distro>/key`. There are no snapshots:
    /// the scenarios leave the machine changed, so attach only to a disposable one.
    fn attach(
        d: Distro,
        dir: PathBuf,
        lock: fs::File,
        port: &str,
        prefer: Option<&str>,
    ) -> Result<Vm> {
        let port: u16 = port
            .parse()
            .context("TW_VM_ATTACH must be the SSH port of the running guest")?;
        ensure!(
            dir.join("key").exists(),
            "TW_VM_ATTACH: no key at {}",
            dir.join("key").display()
        );
        let mut vm = Vm {
            distro: d,
            dir,
            port,
            child: None,
            _lock: lock,
            booted: "attached".into(),
        };
        vm.wait_ssh(10)?;
        if let Some(p) = prefer
            && vm.sudo(&format!("test -e {}", attach_marker(p)))?.ok()
        {
            vm.booted = p.to_owned();
        }
        println!("{} attached on port {port} ({})", d.name, vm.booted);
        Ok(vm)
    }

    fn download(d: &Distro, cache: &Path, image: &Path) -> Result<()> {
        let sums = cache.join(format!("{}S", d.sum_tool.to_uppercase()));
        let part = cache.join(format!("{}.part", d.image));
        run_checked(
            "curl",
            &[
                "-fsSL",
                &format!("{}/{}S", d.url, d.sum_tool.to_uppercase()),
                "-o",
                &sums.to_string_lossy(),
            ],
        )?;
        run_checked(
            "curl",
            &[
                "-fsSL",
                &format!("{}/{}", d.url, d.image),
                "-o",
                &part.to_string_lossy(),
            ],
        )?;
        fs::rename(part, image)?;
        Ok(())
    }

    fn first_time_setup(d: &Distro, dir: &Path, image: &Path) -> Result<()> {
        let sums = fs::read_to_string(
            image
                .parent()
                .unwrap()
                .join(format!("{}S", d.sum_tool.to_uppercase())),
        )?;
        let hash = sums
            .lines()
            .find_map(|l| {
                let mut p = l.split_whitespace();
                let (h, f) = (p.next()?, p.next()?);
                (f.trim_start_matches('*') == d.image).then(|| h.to_owned())
            })
            .context("image not listed in the checksum file")?;
        let mut child = Command::new(d.sum_tool)
            .arg("-c")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        writeln!(child.stdin.take().unwrap(), "{hash}  {}", image.display())?;
        ensure!(child.wait()?.success(), "image checksum mismatch");
        if !dir.join("key").exists() {
            run_checked(
                "ssh-keygen",
                &[
                    "-q",
                    "-t",
                    "ed25519",
                    "-N",
                    "",
                    "-f",
                    &dir.join("key").to_string_lossy(),
                ],
            )?;
        }
        let key = fs::read_to_string(dir.join("key.pub"))?;
        fs::write(
            dir.join("user-data"),
            format!(
                "#cloud-config\nusers:\n  - name: twtest\n    shell: /bin/bash\n    sudo: ALL=(ALL) NOPASSWD:ALL\n    ssh_authorized_keys: [{}]\nssh_pwauth: false\n",
                key.trim()
            ),
        )?;
        fs::write(
            dir.join("meta-data"),
            format!("instance-id: tw-quick-{}\n", d.name),
        )?;
        run_checked(
            "cloud-localds",
            &[
                &dir.join("seed.iso").to_string_lossy(),
                &dir.join("user-data").to_string_lossy(),
                &dir.join("meta-data").to_string_lossy(),
            ],
        )?;
        run_checked(
            "qemu-img",
            &[
                "create",
                "-f",
                "qcow2",
                "-F",
                "qcow2",
                "-b",
                &image.to_string_lossy(),
                &dir.join("disk.qcow2").to_string_lossy(),
                "8G",
            ],
        )?;
        let _ = fs::remove_file(dir.join("known_hosts"));
        Ok(())
    }

    pub fn ssh_command(&self) -> Command {
        let mut c = Command::new("ssh");
        c.args(["-i", &self.dir.join("key").to_string_lossy()])
            .args(["-p", &self.port.to_string()])
            .args([
                "-o",
                "BatchMode=yes",
                "-o",
                "StrictHostKeyChecking=accept-new",
            ])
            .args([
                "-o",
                &format!(
                    "UserKnownHostsFile={}",
                    self.dir.join("known_hosts").display()
                ),
            ])
            .args(["-o", "ConnectTimeout=10", "twtest@127.0.0.1"]);
        c
    }

    pub fn ssh_ok(&self) -> bool {
        self.ssh_command()
            .arg("true")
            .stdin(Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success())
    }

    pub fn wait_ssh(&self, tries: u32) -> Result<()> {
        for _ in 0..tries {
            if self.ssh_ok() {
                return Ok(());
            }
            sleep(Duration::from_secs(1));
        }
        bail!("the guest did not accept SSH logins")
    }

    /// Retries only when SSH itself could not connect (the script never started).
    fn exec(&self, remote: &str, stdin: &[u8]) -> Result<Out> {
        let mut out = self.exec_once(remote, stdin)?;
        for _ in 0..8 {
            let refused = out.status == 255
                && [
                    "kex_exchange_identification",
                    "Connection reset",
                    "Connection refused",
                    "Connection timed out",
                ]
                .iter()
                .any(|m| out.stderr.contains(m));
            if !refused {
                break;
            }
            sleep(Duration::from_secs(3));
            out = self.exec_once(remote, stdin)?;
        }
        Ok(out)
    }

    fn exec_once(&self, remote: &str, stdin: &[u8]) -> Result<Out> {
        let mut child = self
            .ssh_command()
            .arg(remote)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let data = stdin.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = input.write_all(&data);
        });
        let out = child.wait_with_output()?;
        let _ = writer.join();
        Ok(Out {
            status: out.status.code().unwrap_or(255),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }

    /// Runs a script as the unprivileged guest user.
    pub fn run_plain(&self, script: &str) -> Result<Out> {
        self.exec("bash -s", script.as_bytes())
    }

    /// Runs a script as root in the guest (`set -uo pipefail` is on; `set -e` is not).
    pub fn sudo(&self, script: &str) -> Result<Out> {
        self.exec(
            "sudo bash -s",
            format!("set -uo pipefail\n{script}\n").as_bytes(),
        )
    }

    /// Copies a host file into the guest (as root, so any path works).
    pub fn push(&self, local: &Path, remote: &str, mode: &str) -> Result<()> {
        let data =
            fs::read(local).with_context(|| format!("could not read {}", local.display()))?;
        let out = self.exec(
            &format!("sudo install -D -m {mode} /dev/stdin '{remote}'"),
            &data,
        )?;
        ensure!(out.ok(), "copy to {remote} failed: {}", out.text());
        Ok(())
    }

    pub fn sync_time(&self) -> Result<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        ensure!(
            self.sudo(&format!("date -s @{now} >/dev/null"))?.ok(),
            "could not set the guest clock"
        );
        Ok(())
    }

    /// Asks the guest to reboot and waits until SSH works again (the QEMU process stays up).
    pub fn reboot_and_wait(&self) -> Result<()> {
        if self.child.is_none() {
            let here = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
            let there = self.sudo("cat /proc/sys/kernel/random/boot_id")?.stdout;
            ensure!(
                here.trim() != there.trim(),
                "the attached guest is the machine running this test: a reboot would end the test"
            );
        }
        // Under software emulation udev can miss the default 90 s for /boot and /boot/efi,
        // which drops the guest into emergency mode. This has nothing to do with `ht`.
        ensure!(
            self.sudo("mkdir -p /etc/systemd/system.conf.d && printf '[Manager]\\nDefaultDeviceTimeoutSec=900s\\n' >/etc/systemd/system.conf.d/90-slow-emulation.conf")?
                .ok(),
            "could not raise the guest device timeout"
        );
        let _ = self.exec("sudo systemctl reboot", b"");
        sleep(Duration::from_secs(25));
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2400) {
            if self.ssh_ok() {
                return Ok(());
            }
            sleep(Duration::from_secs(3));
        }
        bail!("the guest did not come back after the reboot")
    }

    pub fn save_snapshot(&self, tag: &str) -> Result<()> {
        if self.child.is_none() {
            ensure!(
                self.sudo(&format!("touch {}", attach_marker(tag)))?.ok(),
                "could not mark the attached guest as `{tag}`"
            );
            return Ok(());
        }
        let mut sock = UnixStream::connect(self.dir.join("qmp"))?;
        sock.set_read_timeout(Some(Duration::from_secs(120)))?;
        let mut reader = BufReader::new(sock.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let requests = [
            serde_json::json!({"execute": "qmp_capabilities"}),
            serde_json::json!({"execute": "human-monitor-command", "arguments": {"command-line": format!("savevm {tag}")}}),
        ];
        for request in requests {
            writeln!(sock, "{request}")?;
            loop {
                line.clear();
                reader.read_line(&mut line)?;
                let reply: serde_json::Value = serde_json::from_str(&line)?;
                if reply.get("event").is_some() {
                    continue;
                }
                let ret = reply.get("return");
                ensure!(
                    ret == Some(&serde_json::json!({})) || ret == Some(&serde_json::json!("")),
                    "QMP error: {reply}"
                );
                break;
            }
        }
        Ok(())
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
