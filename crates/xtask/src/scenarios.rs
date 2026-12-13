use crate::vm::{Out, Vm};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

/// Prints to the terminal and to artifacts/<mode>/<distro>.log.
pub struct Log(fs::File);
impl Log {
    fn new(mode: &str, distro: &str) -> Result<Log> {
        let dir = PathBuf::from("artifacts").join(mode);
        fs::create_dir_all(&dir)?;
        Ok(Log(fs::File::create(dir.join(format!("{distro}.log")))?))
    }
    pub fn line(&mut self, text: &str) {
        println!("{text}");
        let _ = writeln!(self.0, "{text}");
    }
    pub fn step(&mut self, text: &str) {
        self.line(&format!("== {text}"));
    }
    pub fn pass(&mut self, text: &str) {
        self.line(&format!("PASS {text}"));
    }
}

fn need(out: &Out, what: &str) -> Result<()> {
    ensure!(
        out.ok(),
        "FAIL: {what} (exit {}): {}",
        out.status,
        out.text().trim()
    );
    Ok(())
}
fn need_fail(out: &Out, what: &str) -> Result<()> {
    ensure!(
        !out.ok(),
        "FAIL: {what} should have been refused, but it succeeded: {}",
        out.text().trim()
    );
    Ok(())
}
fn need_has(out: &Out, needle: &str, what: &str) -> Result<()> {
    ensure!(
        out.text().contains(needle),
        "FAIL: {what}: expected `{needle}` in: {}",
        out.text().trim()
    );
    Ok(())
}

/// First ID printed after `marker` (digits and dashes).
fn id_after(text: &str, marker: &str) -> Result<String> {
    let rest = text
        .split(marker)
        .nth(1)
        .with_context(|| format!("`{marker}` not found in: {text}"))?;
    let id: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    ensure!(!id.is_empty(), "no ID after `{marker}`");
    Ok(id)
}

fn workspace_version() -> Result<String> {
    let text = fs::read_to_string("Cargo.toml")?;
    text.lines()
        .find_map(|l| {
            l.strip_prefix("version = \"")
                .and_then(|v| v.strip_suffix('"'))
        })
        .map(str::to_owned)
        .context("version not found in Cargo.toml")
}

fn host_sha256(path: &Path) -> Result<String> {
    let out = Command::new("sha256sum").arg(path).output()?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_owned())
}

pub fn run(distro: &str, mode: &str) -> Result<()> {
    let mut log = Log::new(mode, distro)?;
    if mode != "release" {
        let status = Command::new("cargo")
            .args(["build", "--release", "--locked", "-p", "tw"])
            .status()?;
        ensure!(status.success(), "cargo build failed");
    }
    let vm = Vm::boot(distro, None)?;
    log.line(&format!(
        "{} started from snapshot `{}`",
        vm.distro.name, vm.booted
    ));
    vm.wait_ssh(90)?;
    vm.sync_time()?;
    let result = match mode {
        "smoke" => smoke(&vm, &mut log),
        "release" => release(&vm, &mut log),
        "fix" => fix(&vm, &mut log),
        "kernel" => kernel(&vm, &mut log),
        _ => bail!("unknown mode"),
    };
    match &result {
        Ok(()) => log.pass(mode),
        Err(e) => log.line(&format!("{e:#}")),
    }
    result
}

fn swappiness(vm: &Vm) -> Result<String> {
    Ok(vm.sudo("sysctl -n vm.swappiness")?.stdout.trim().to_owned())
}

fn smoke(vm: &Vm, log: &mut Log) -> Result<()> {
    log.step(
        "install the freshly built tw and run scan, bench, plan, apply, bench --after, rollback",
    );
    vm.push(Path::new("target/release/tw"), "/usr/local/bin/tw", "0755")?;
    need(
        &vm.sudo("sysctl -w vm.swappiness=60 >/dev/null")?,
        "set swappiness 60",
    )?;
    need(&vm.sudo("tw scan >/dev/null")?, "tw scan")?;
    need(
        &vm.sudo("echo MEASURE | tw bench --cpu-only >/dev/null")?,
        "baseline",
    )?;
    need_has(
        &vm.sudo("tw plan low-latency")?,
        "vm.swappiness: 60 → 10",
        "plan",
    )?;
    let apply = vm.sudo("printf 'APPLY\\n' | tw apply low-latency")?;
    need(&apply, "apply")?;
    let id = id_after(&apply.stdout, "sudo tw rollback ")?;
    ensure!(swappiness(vm)? == "10", "swappiness was not applied");
    need(
        &vm.sudo("echo MEASURE | tw bench --cpu-only --after >/dev/null")?,
        "after",
    )?;
    need(&vm.sudo(&format!("tw rollback {id}"))?, "rollback")?;
    ensure!(swappiness(vm)? == "60", "swappiness was not restored");
    need(
        &vm.sudo("test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf")?,
        "config file removed",
    )?;
    log.pass("scan, bench, plan, apply, rollback");
    Ok(())
}

fn release(vm: &Vm, log: &mut Log) -> Result<()> {
    let version = workspace_version()?;
    let name = format!("tw-{version}-x86_64-linux-musl");
    let file = PathBuf::from("dist").join(&name);
    ensure!(
        file.exists(),
        "dist/{name} is missing; run tests/release.sh first"
    );
    log.step("copy the released file and its checksum into a clean guest without Rust");
    vm.push(&file, &format!("/home/twtest/rel/{name}"), "0755")?;
    vm.push(
        Path::new("dist/SHA256SUMS"),
        "/home/twtest/rel/SHA256SUMS",
        "0644",
    )?;
    need(
        &vm.sudo("chown -R twtest:twtest /home/twtest/rel")?,
        "chown",
    )?;
    need_fail(
        &vm.run_plain("command -v cargo || command -v rustc")?,
        "no Rust toolchain in the guest",
    )?;
    let os = vm.run_plain(
        ". /etc/os-release; echo \"$PRETTY_NAME, kernel $(uname -r), no Rust toolchain\"",
    )?;
    log.line(&format!("guest: {}", os.stdout.trim()));
    need(
        &vm.run_plain(&format!(
            "cd ~/rel && grep ' {name}$' SHA256SUMS | sha256sum -c -"
        ))?,
        "checksum of the release",
    )?;
    need_fail(
        &vm.run_plain(&format!("cd ~/rel && cp {name} tampered && printf x >>tampered && grep ' {name}$' SHA256SUMS | sed 's/{name}/tampered/' | sha256sum -c -"))?,
        "a modified copy must fail the checksum",
    )?;
    log.pass("checksum accepts the release and rejects a modified copy");
    need(&vm.sudo(&format!("install -m 0755 /home/twtest/rel/{name} /usr/local/bin/tw && rm -rf /var/lib/tunewright"))?, "install")?;
    need_has(
        &vm.run_plain("tw --version")?,
        &format!("tw {version}"),
        "version",
    )?;
    need(&vm.run_plain("tw scan >/dev/null")?, "scan")?;
    need_has(
        &vm.run_plain("tw plan low-latency")?,
        "vm.swappiness",
        "plan",
    )?;
    need_has(&vm.sudo("tw audit")?, "SECURITY AUDIT", "audit")?;
    need_has(
        &vm.run_plain("tw fix list")?,
        "ssh-root-login-off",
        "fix list",
    )?;
    need_has(&vm.sudo("tw kernel check")?, "KERNEL CHECK", "kernel check")?;
    need_has(
        &vm.run_plain("tw kernel template low-latency")?,
        "CONFIG_PREEMPT",
        "kernel template",
    )?;
    log.pass("read-only commands");
    need(
        &vm.sudo("sysctl -w vm.swappiness=60 >/dev/null")?,
        "swappiness 60",
    )?;
    need(
        &vm.sudo("echo MEASURE | tw bench --cpu-only >/dev/null")?,
        "baseline",
    )?;
    let apply = vm.sudo("printf 'APPLY\\n' | tw apply low-latency")?;
    need(&apply, "apply")?;
    let id = id_after(&apply.stdout, "sudo tw rollback ")?;
    ensure!(swappiness(vm)? == "10", "not applied");
    need(
        &vm.sudo("echo MEASURE | tw bench --cpu-only --after >/dev/null")?,
        "after",
    )?;
    need(
        &vm.sudo("tw report --format markdown | grep . >/dev/null")?,
        "report",
    )?;
    need(
        &vm.sudo(&format!("tw rollback {id} >/dev/null"))?,
        "rollback",
    )?;
    ensure!(swappiness(vm)? == "60", "not restored");
    need(
        &vm.sudo(
            "test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf && rm -rf /var/lib/tunewright",
        )?,
        "file removed",
    )?;
    log.pass("measure, apply, report, rollback with the released binary");
    let guest_sum = vm.sudo("sha256sum /usr/local/bin/tw")?.stdout;
    let guest_sum = guest_sum.split_whitespace().next().unwrap_or("").to_owned();
    ensure!(
        guest_sum == host_sha256(&file)?,
        "the file in the guest differs from dist/{name}"
    );
    log.line(&format!(
        "{guest_sum}  /usr/local/bin/tw (identical to dist/{name})"
    ));
    Ok(())
}

fn sshd(vm: &Vm, key: &str) -> Result<String> {
    Ok(vm
        .sudo(&format!("sshd -T | awk '$1==\"{key}\"{{print $2}}'"))?
        .stdout
        .trim()
        .to_owned())
}

fn fix(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/tw"), "/usr/local/bin/tw", "0755")?;
    let root_file = "/etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf";
    let pw_file = "/etc/ssh/sshd_config.d/00-tunewright-ssh-password-off.conf";
    log.step("1 prepare weak settings; refusal without key-login evidence");
    need(
        &vm.sudo("rm -rf /var/lib/tunewright /etc/ssh/sshd_config.d/00-tunewright-* /etc/ssh/sshd_config.d/00-aaa.conf; printf 'PermitRootLogin yes\\nPasswordAuthentication yes\\nKbdInteractiveAuthentication yes\\n' >/etc/ssh/sshd_config.d/10-test.conf; systemctl reload ssh 2>/dev/null || systemctl reload sshd")?,
        "prepare",
    )?;
    let (root_now, pass_now) = (
        sshd(vm, "permitrootlogin")?,
        sshd(vm, "passwordauthentication")?,
    );
    ensure!(
        root_now == "yes" && pass_now == "yes",
        "weak settings not active: permitrootlogin={root_now:?} passwordauthentication={pass_now:?}; drop-ins: {}",
        vm.sudo("ls -l /etc/ssh/sshd_config.d/; grep -rn 'Permit\\|PasswordAuth' /etc/ssh/sshd_config /etc/ssh/sshd_config.d/ 2>&1 | head -20")?.text()
    );
    let audit = vm.sudo("tw audit")?;
    need_has(
        &audit,
        "tw fix preview ssh-root-login-off",
        "audit offers the root fix",
    )?;
    need_has(
        &audit,
        "tw fix preview ssh-password-off",
        "audit offers the password fix",
    )?;
    need_has(
        &vm.sudo("tw fix preview ssh-password-off")?,
        "Conditions: met",
        "preview with a key login present",
    )?;
    need(
        &vm.sudo(&format!("test ! -e {pw_file}"))?,
        "preview must not write a file",
    )?;
    // Drop every key-login line from the journal, in the SAME session as the apply (a new SSH
    // login would add a fresh key-login line). The password fix must then be refused.
    let refused = vm.sudo(
        "sleep 3; journalctl --rotate; journalctl --vacuum-time=1s >/dev/null 2>&1; sleep 2; printf 'APPLY\\nKEY LOGIN OK\\n' | tw fix apply ssh-password-off",
    )?;
    need_fail(&refused, "password fix without key-login evidence")?;
    need_has(&refused, "no successful key login", "refusal text")?;
    need(
        &vm.sudo(&format!("test ! -e {pw_file}"))?,
        "no file after refusal",
    )?;
    log.pass("refusal without key login evidence");

    log.step("2 wrong words, ordering conflict, foreign file");
    need_fail(
        &vm.sudo("echo NO | tw fix apply ssh-root-login-off")?,
        "apply without APPLY",
    )?;
    need_fail(
        &vm.sudo("printf 'APPLY\\nnope\\n' | tw fix apply ssh-password-off")?,
        "apply without KEY LOGIN OK",
    )?;
    need(
        &vm.sudo(&format!("test ! -e {root_file}"))?,
        "no file after wrong words",
    )?;
    need(
        &vm.sudo("echo 'PermitRootLogin yes' >/etc/ssh/sshd_config.d/00-aaa.conf")?,
        "earlier drop-in",
    )?;
    let conflict = vm.sudo("echo APPLY | tw fix apply ssh-root-login-off")?;
    need_fail(&conflict, "conflicting earlier setting")?;
    need_has(&conflict, "earlier setting wins", "conflict text")?;
    need(
        &vm.sudo(&format!(
            "test ! -e {root_file}; rm -f /etc/ssh/sshd_config.d/00-aaa.conf"
        ))?,
        "conflicting fix undone",
    )?;
    need(
        &vm.sudo(&format!("echo 'PermitRootLogin yes' >{root_file}"))?,
        "foreign file",
    )?;
    need_fail(
        &vm.sudo("echo APPLY | tw fix apply ssh-root-login-off")?,
        "foreign file at our path",
    )?;
    need(
        &vm.sudo(&format!(
            "grep -qx 'PermitRootLogin yes' {root_file} && rm {root_file}"
        ))?,
        "foreign file untouched",
    )?;
    log.pass("wrong words, ordering conflict, foreign file");

    log.step("3 apply two fixes; effective settings; timers armed");
    // A fresh SSH login (this call) puts a key-login line back into the journal.
    let a_out = vm.sudo("echo APPLY | tw fix apply ssh-root-login-off")?;
    need(&a_out, "apply root fix")?;
    let a = id_after(&a_out.stdout, "tw fix confirm ")?;
    let b_out = vm.sudo("printf 'APPLY\\nKEY LOGIN OK\\n' | tw fix apply ssh-password-off")?;
    need(&b_out, "apply password fix")?;
    let b = id_after(&b_out.stdout, "tw fix confirm ")?;
    for (key, want) in [
        ("permitrootlogin", "no"),
        ("passwordauthentication", "no"),
        ("kbdinteractiveauthentication", "no"),
    ] {
        ensure!(sshd(vm, key)? == want, "{key} is not {want}");
    }
    need(
        &vm.sudo(&format!(
            "systemctl is-active tunewright-fix-{a}.timer tunewright-fix-{b}.timer"
        ))?,
        "both timers active",
    )?;
    need_fail(
        &vm.sudo(&format!("echo wrong | tw fix confirm {b}"))?,
        "confirm without ACCESS OK",
    )?;
    log.pass("applied; timers armed; effective settings verified");

    log.step("4 a NEW key login works, then confirm the password fix");
    need_has(
        &vm.run_plain("echo new-session-key-login-ok")?,
        "new-session-key-login-ok",
        "new session",
    )?;
    need(
        &vm.sudo(&format!("echo 'ACCESS OK' | tw fix confirm {b}"))?,
        "confirm",
    )?;
    need_fail(
        &vm.sudo(&format!(
            "systemctl is-active --quiet tunewright-fix-{b}.timer"
        ))?,
        "timer stopped after confirm",
    )?;
    log.pass("confirm from a new session");

    log.step("5 the unconfirmed root fix is undone by the timer (about 5 minutes)");
    let start = Instant::now();
    while sshd(vm, "permitrootlogin")? == "no" && start.elapsed() < Duration::from_secs(480) {
        std::thread::sleep(Duration::from_secs(5));
    }
    ensure!(
        sshd(vm, "permitrootlogin")? == "yes",
        "the timer did not undo the root fix"
    );
    need(
        &vm.sudo(&format!("test ! -e {root_file}"))?,
        "file removed by the timer",
    )?;
    need(&vm.sudo(&format!("for i in $(seq 1 20); do grep -q rolled_back /var/lib/tunewright/fixes/{a}.json && exit 0; sleep 1; done; exit 1"))?, "journal state rolled_back")?;
    ensure!(
        sshd(vm, "passwordauthentication")? == "no",
        "the confirmed fix was undone too"
    );
    need_fail(
        &vm.sudo(&format!("echo 'ACCESS OK' | tw fix confirm {a}"))?,
        "late confirm",
    )?;
    need_fail(
        &vm.sudo(&format!(
            "systemctl list-unit-files | grep -q tunewright-fix-{a}"
        ))?,
        "timer units cleaned",
    )?;
    log.pass("timer undid only the unconfirmed fix");
    need(
        &vm.sudo(&format!("tw fix rollback {b}"))?,
        "manual rollback",
    )?;
    ensure!(
        sshd(vm, "passwordauthentication")? == "yes",
        "manual rollback did not restore"
    );
    need(&vm.sudo(&format!("test ! -e {pw_file}; rm -f /etc/ssh/sshd_config.d/10-test.conf; systemctl reload ssh 2>/dev/null || systemctl reload sshd"))?, "cleanup")?;
    // sshd was just reloaded; the first connection can be reset while it settles.
    let mut last = vm.run_plain("echo final-key-login-ok")?;
    for _ in 0..5 {
        if last.text().contains("final-key-login-ok") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        last = vm.run_plain("echo final-key-login-ok")?;
    }
    need_has(&last, "final-key-login-ok", "final key login")?;
    log.pass("manual rollback restores the original");

    log.step(
        "6 firewall: apply, keep access, confirm, undo; then the timer undoes an unconfirmed one",
    );
    let have = vm.sudo("test -x /usr/sbin/ufw || (apt-get install -y -q ufw >/dev/null 2>&1; test -x /usr/sbin/ufw)")?;
    if !have.ok() {
        log.line("SKIPPED: ufw is not installed in the guest and could not be installed");
    } else {
        need(
            &vm.sudo("ufw --force reset >/dev/null; ufw disable >/dev/null; ufw status | grep -q inactive")?,
            "start with ufw off",
        )?;
        need_has(
            &vm.sudo("tw fix preview firewall-ufw")?,
            "allow 22/tcp",
            "preview lists SSH",
        )?;
        need_fail(
            &vm.sudo("echo NO | tw fix apply firewall-ufw")?,
            "apply without APPLY",
        )?;
        let out = vm.sudo("echo APPLY | tw fix apply firewall-ufw")?;
        need(&out, "apply firewall")?;
        let f = id_after(&out.stdout, "tw fix confirm ")?;
        need(
            &vm.sudo("ufw status | grep -q 'Status: active'")?,
            "ufw is active",
        )?;
        need_has(
            &vm.run_plain("echo ssh-through-firewall-ok")?,
            "ssh-through-firewall-ok",
            "a NEW ssh login works with the firewall on",
        )?;
        need(
            &vm.sudo(&format!("echo 'ACCESS OK' | tw fix confirm {f}"))?,
            "confirm firewall",
        )?;
        need(
            &vm.sudo(&format!("tw fix rollback {f}"))?,
            "rollback firewall",
        )?;
        need(
            &vm.sudo("ufw status | grep -q inactive")?,
            "ufw off after rollback",
        )?;
        need(
            &vm.sudo("ufw show added | grep -q 'allow 22/tcp'; test $? -ne 0")?,
            "added rules removed",
        )?;
        // Unconfirmed: the timer must switch it off by itself.
        need(
            &vm.sudo("echo APPLY | tw fix apply firewall-ufw")?,
            "apply firewall again",
        )?;
        let start = Instant::now();
        while vm.sudo("ufw status | grep -q 'Status: active'")?.ok()
            && start.elapsed() < Duration::from_secs(480)
        {
            std::thread::sleep(Duration::from_secs(5));
        }
        need(
            &vm.sudo("ufw status | grep -q inactive")?,
            "the timer switched ufw off",
        )?;
        need_has(
            &vm.run_plain("echo ssh-after-timer-ok")?,
            "ssh-after-timer-ok",
            "ssh after the timer",
        )?;
        log.pass("firewall fix: access kept, confirm, rollback and timer undo");
    }

    log.step("7 automatic security updates fix");
    let have = vm.sudo("test -x /usr/bin/unattended-upgrade || (apt-get install -y -q unattended-upgrades >/dev/null 2>&1; test -x /usr/bin/unattended-upgrade)")?;
    if !have.ok() {
        log.line(
            "SKIPPED: unattended-upgrades is not installed in the guest and could not be installed",
        );
    } else {
        need(&vm.sudo("rm -f /etc/apt/apt.conf.d/20auto-upgrades; printf 'APT::Periodic::Unattended-Upgrade \"0\";\n' >/etc/apt/apt.conf.d/20auto-upgrades")?, "start with updates off")?;
        let out = vm.sudo("echo APPLY | tw fix apply auto-updates-on")?;
        need(&out, "apply auto-updates")?;
        let u = id_after(&out.stdout, "tw fix rollback ")?;
        need(
            &vm.sudo("apt-config dump | grep -q 'APT::Periodic::Unattended-Upgrade \"1\"'")?,
            "apt really uses the new value",
        )?;
        need(
            &vm.sudo(&format!("tw fix rollback {u}"))?,
            "rollback auto-updates",
        )?;
        need(
            &vm.sudo("test ! -e /etc/apt/apt.conf.d/52tunewright-auto-upgrades")?,
            "file removed",
        )?;
        need(
            &vm.sudo("rm -f /etc/apt/apt.conf.d/20auto-upgrades")?,
            "cleanup",
        )?;
        log.pass("automatic updates fix applies and rolls back");
    }
    Ok(())
}

fn kernel(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/tw"), "/usr/local/bin/tw", "0755")?;
    let tw = |s: &str| vm.sudo(s);
    let grub_next =
        || -> Result<bool> { Ok(tw("grub-editenv list | grep -q '^next_entry=.'")?.ok()) };
    let saved = || -> Result<String> {
        Ok(tw("grub-editenv list | grep ^saved_entry= || true")?
            .stdout
            .trim()
            .to_owned())
    };

    log.step("1 install a second distribution kernel and set up grub like an administrator would");
    need(&tw("rm -rf /var/lib/tunewright")?, "clean state")?;
    let old = tw("uname -r")?.stdout.trim().to_owned();
    need(
        &tw("DEBIAN_FRONTEND=noninteractive apt-get update -qq >/dev/null 2>&1")?,
        "apt update",
    )?;
    let pattern = if tw(". /etc/os-release; [ \"$ID\" = ubuntu ]")?.ok() {
        "^linux-image-[0-9][0-9.]*-[0-9]+-generic$"
    } else {
        "^linux-image-[0-9][0-9.]*\\+deb[0-9]+-amd64$"
    };
    let found = tw(&format!(
        "apt-cache search --names-only '{pattern}' | awk '{{print $1}}' | sed 's/^linux-image-//' | grep -vx '{old}' | sort -V | head -1"
    ))?;
    let cand = found.stdout.trim().to_owned();
    ensure!(!cand.is_empty(), "no second kernel found in the archive");
    log.line(&format!("old={old} candidate={cand}"));
    need(
        &tw(&format!(
            "DEBIAN_FRONTEND=noninteractive apt-get install -y -qq linux-image-{cand} >/var/tmp/apt.log 2>&1 || {{ tail -5 /var/tmp/apt.log; exit 1; }}"
        ))?,
        "install the second kernel",
    )?;
    need(
        &tw(&format!(
            "test -e /boot/vmlinuz-{cand} -a -e /boot/initrd.img-{cand}"
        ))?,
        "kernel files present",
    )?;
    need(
        &tw(
            "sed -i 's/^GRUB_DEFAULT=.*/GRUB_DEFAULT=saved/' /etc/default/grub; grep -q '^GRUB_DEFAULT=saved' /etc/default/grub || echo GRUB_DEFAULT=saved >>/etc/default/grub; update-grub >/dev/null 2>&1 && (grub-set-default 0 2>/dev/null; true)",
        )?,
        "grub setup",
    )?;
    let check = tw("tw kernel check")?;
    need_has(&check, "available", "one-time trial boot available")?;
    need_has(&check, "hangs later", "limits are listed")?;
    need(
        &tw("echo MEASURE | tw bench --cpu-only >/dev/null")?,
        "baseline on the old kernel",
    )?;
    // Test seam: a real package writes this state through `tw kernel install` (unit-tested).
    need(
        &tw(&format!(
            "mkdir -p /var/lib/tunewright/kernel && printf '{{\"candidate\":\"{cand}\",\"state\":\"installed\",\"previous_default\":null,\"trial_entry\":null,\"trial_requested_unix\":0}}' >/var/lib/tunewright/kernel/state.json"
        ))?,
        "candidate state",
    )?;
    let before = saved()?;
    log.pass("second kernel installed, baseline taken");

    log.step("2 trial boot is one-time: arm, reboot into the candidate, reboot again and land on the old kernel");
    need_fail(
        &tw(&format!("echo NO | tw kernel trial {cand}"))?,
        "arm without TRIAL BOOT",
    )?;
    need(
        &tw(&format!("echo 'TRIAL BOOT' | tw kernel trial {cand}"))?,
        "arm the trial",
    )?;
    ensure!(grub_next()?, "next_entry was not set");
    ensure!(saved()? == before, "the trial changed the default");
    vm.reboot_and_wait()?;
    ensure!(
        tw("uname -r")?.stdout.trim() == cand,
        "the candidate did not boot"
    );
    ensure!(
        !grub_next()?,
        "next_entry is still set after the trial boot"
    );
    need_has(&tw("tw kernel status")?, &cand, "status")?;
    log.pass("booted the candidate once");
    vm.reboot_and_wait()?;
    ensure!(
        tw("uname -r")?.stdout.trim() == old,
        "no fallback to the old kernel"
    );
    log.pass("second boot fell back to the old default kernel");
    need(
        &tw(&format!("echo 'TRIAL BOOT' | tw kernel trial {cand}"))?,
        "re-arm",
    )?;

    log.step("3 promote is refused without a measurement on the candidate");
    vm.reboot_and_wait()?;
    ensure!(
        tw("uname -r")?.stdout.trim() == cand,
        "not on the candidate"
    );
    let early = tw("printf 'MAKE DEFAULT\\n' | tw kernel promote")?;
    need_fail(&early, "promote without a measurement")?;
    need_has(&early, "No before/after", "refusal text")?;
    ensure!(saved()? == before, "the default changed");
    let mut promotable = false;
    for attempt in 1..=3 {
        need(
            &tw("echo MEASURE | tw kernel measure --cpu-only >/var/tmp/measure.txt 2>&1")?,
            "measure on the candidate",
        )?;
        let verdict = tw("printf 'x\\n' | tw kernel promote")?;
        if verdict.text().contains("Worse than") {
            log.line(&format!(
                "try {attempt}: measured worse (VM noise); repeating"
            ));
        } else {
            promotable = true;
            break;
        }
    }
    need_fail(
        &tw("printf 'nope\\n' | tw kernel promote")?,
        "promote without MAKE DEFAULT",
    )?;
    if promotable {
        need(&tw("echo 'MAKE DEFAULT' | tw kernel promote")?, "promote")?;
        ensure!(saved()?.contains(&cand), "the default is not the candidate");
        log.pass("promoted after measurement and typed consent");
    } else {
        log.line("NOTE: every measurement was worse in the VM; the gate refused promotion (expected behaviour)");
    }
    vm.reboot_and_wait()?;
    if promotable {
        ensure!(
            tw("uname -r")?.stdout.trim() == cand,
            "the promoted kernel did not boot by default"
        );
        need(&tw("echo 'REVERT KERNEL' | tw kernel revert")?, "revert")?;
        ensure!(saved()? == before, "revert did not restore the default");
        log.pass("revert restored the previous default");
        vm.reboot_and_wait()?;
        ensure!(
            tw("uname -r")?.stdout.trim() == old,
            "not back on the old kernel after revert"
        );
        log.pass("back on the old kernel after revert");
    } else {
        need(&tw("tw kernel abandon")?, "abandon")?;
        ensure!(!grub_next()?, "abandon left next_entry");
        log.pass("abandon");
    }
    Ok(())
}
