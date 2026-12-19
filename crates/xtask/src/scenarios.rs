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

/// Last ID printed after `marker` (digits and dashes). Mentions without an ID,
/// such as `sudo ht rollback ID` in a consent prompt, are skipped.
fn id_after(text: &str, marker: &str) -> Result<String> {
    text.split(marker)
        .skip(1)
        .map(|rest| {
            rest.trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '-')
                .collect::<String>()
        })
        .filter(|id| !id.is_empty())
        .last()
        .with_context(|| format!("no ID after `{marker}` in: {text}"))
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
            .args(["build", "--release", "--locked", "-p", "ht"])
            .status()?;
        ensure!(status.success(), "cargo build failed");
    }
    let prefer = matches!(mode, "bench" | "show").then_some("bench");
    let vm = Vm::boot(distro, prefer)?;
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
        "fix-extra" => fix_extra(&vm, &mut log),
        "kernel" => kernel(&vm, &mut log),
        "run" => run_path(&vm, &mut log),
        "profiles" => profiles(&vm, &mut log),
        "node" => node(&vm, &mut log),
        "tui" => tui_flow(&vm, &mut log),
        "bench" => bench(&vm, &mut log),
        "show" => show(&vm, &mut log),
        "watch" => watch(&vm, &mut log),
        "drift" => drift(&vm, &mut log),
        "maintain" => maintain(&vm, &mut log),
        "totp" => totp(&vm, &mut log),
        _ => bail!("unknown mode"),
    };
    match &result {
        Ok(()) => log.pass(mode),
        Err(e) => log.line(&format!("{e:#}")),
    }
    result
}

/// Day-to-day changes on a real systemd: a service is started, restarted, stopped and switched
/// at boot; files and folders are made, copied, moved and given other permissions; a backup is
/// made and checked; a swap file is made and taken away. Each is checked from outside `ht`.
fn maintain(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;

    log.step("services: start, restart, stop, enable, disable a throwaway unit");
    need(
        &vm.sudo("printf '[Unit]\\nDescription=HostTuner test\\n[Service]\\nExecStart=/bin/sleep infinity\\n[Install]\\nWantedBy=multi-user.target\\n' > /etc/systemd/system/twmaint.service && systemctl daemon-reload")?,
        "the test unit is made",
    )?;
    need(
        &vm.sudo(
            "printf 'START\\n' | ht service start twmaint.service && systemctl is-active twmaint",
        )?,
        "start",
    )?;
    need(
        &vm.sudo("p=$(systemctl show -p MainPID --value twmaint); printf 'RESTART\\n' | ht service restart twmaint.service && q=$(systemctl show -p MainPID --value twmaint); [ \"$p\" != \"$q\" ] && systemctl is-active twmaint")?,
        "restart gives the service a new process",
    )?;
    need(
        &vm.sudo("printf 'ENABLE\\n' | ht service enable twmaint.service && systemctl is-enabled twmaint")?,
        "enable at boot",
    )?;
    need(
        &vm.sudo(
            "printf 'DISABLE\\n' | ht service disable twmaint.service && ! systemctl is-enabled twmaint",
        )?,
        "disable at boot",
    )?;
    need(
        &vm.sudo(
            "printf 'STOP\\n' | ht service stop twmaint.service && ! systemctl is-active twmaint",
        )?,
        "stop",
    )?;
    need(
        &vm.sudo("rm /etc/systemd/system/twmaint.service && systemctl daemon-reload")?,
        "the test unit is removed",
    )?;
    log.pass("services");

    log.step("files: make, copy, move, change permissions, delete");
    need(
        &vm.sudo("printf 'CREATE\\n' | ht files mkdir /srv/twmaint && test -d /srv/twmaint")?,
        "a folder is made",
    )?;
    need(
        &vm.sudo("echo hello > /srv/twmaint/a.txt && printf 'COPY\\n' | ht files copy /srv/twmaint/a.txt /srv/twmaint/b.txt && cmp /srv/twmaint/a.txt /srv/twmaint/b.txt")?,
        "copy",
    )?;
    need(
        &vm.sudo("printf 'MOVE\\n' | ht files move /srv/twmaint/b.txt /srv/twmaint/c.txt && test -f /srv/twmaint/c.txt && ! test -e /srv/twmaint/b.txt")?,
        "move",
    )?;
    need(
        &vm.sudo("printf 'CHANGE\\n' | ht files mode /srv/twmaint/c.txt 600 && [ \"$(stat -c %a /srv/twmaint/c.txt)\" = 600 ]")?,
        "permissions",
    )?;
    need(
        &vm.sudo("printf 'DELETE\\n' | ht files delete /srv/twmaint/c.txt && ! test -e /srv/twmaint/c.txt && test -f /srv/twmaint/a.txt")?,
        "delete takes only what was named",
    )?;
    log.pass("files");

    log.step("backup: set up, make an archive, check it, switch off");
    need(
        &vm.sudo("printf 'BACKUP\\n' | ht backup setup --path /srv/twmaint --keep 2")?,
        "backup setup",
    )?;
    need(&vm.sudo("ht backup run")?, "an archive is made")?;
    need(&vm.sudo("ht backup verify")?, "the archive unpacks")?;
    need(
        &vm.sudo("printf 'BACKUP\\n' | ht backup off")?,
        "backup switched off",
    )?;
    log.pass("backup");

    log.step("swap: make a swap file, then take it away");
    need(
        &vm.sudo("printf 'SWAP\\n' | ht swap create --mib 256 && swapon --show | grep -q .")?,
        "swap is made and in use",
    )?;
    need(
        &vm.sudo("printf 'SWAP\\n' | ht swap remove && ! swapon --show | grep -q . && ! grep -q hosttuner /etc/fstab")?,
        "swap is taken away and leaves nothing in fstab",
    )?;
    log.pass("swap");

    log.step("CIS fixes: a kernel setting and a file mode are changed and put back exactly");
    need(
        &vm.sudo("v=$(sysctl -n fs.suid_dumpable); echo $v > /tmp/twcis.before; sysctl -w fs.suid_dumpable=2 >/dev/null; printf 'FIX\\n' | ht compliance --fix sysctl:fs.suid_dumpable && [ \"$(sysctl -n fs.suid_dumpable)\" = 0 ]")?,
        "the kernel setting is fixed",
    )?;
    need(
        &vm.sudo("printf 'UNDO\\n' | ht compliance --undo sysctl:fs.suid_dumpable && [ \"$(sysctl -n fs.suid_dumpable)\" = 2 ]")?,
        "the undo puts the earlier value back",
    )?;
    need(
        &vm.sudo("chmod 664 /etc/group && printf 'FIX\\n' | ht compliance --fix mode:/etc/group && [ \"$(stat -c %a /etc/group)\" = 644 ] && printf 'UNDO\\n' | ht compliance --undo mode:/etc/group && [ \"$(stat -c %a /etc/group)\" = 664 ]; r=$?; chmod 644 /etc/group; exit $r")?,
        "a file mode is fixed and put back",
    )?;
    log.pass("cis fixes");

    log.step("cleanup: a cached package file is removed, nothing else");
    need(
        &vm.sudo("mkdir -p /var/cache/apt/archives && echo x > /var/cache/apt/archives/twtest.deb && echo keep > /srv/twmaint/keep.txt && printf 'CLEAN\\n' | ht clean apt-cache && ! test -e /var/cache/apt/archives/twtest.deb && test -f /srv/twmaint/keep.txt")?,
        "cleanup removes the cache file and leaves other files",
    )?;
    log.pass("cleanup");

    log.step("logrotate: a large log gets a rule, then the rule is taken back");
    need(
        &vm.sudo("command -v logrotate >/dev/null || { apt-get update -qq >/dev/null; DEBIAN_FRONTEND=noninteractive apt-get install -y logrotate >/dev/null; }; fallocate -l 60M /var/log/twlog.log && printf 'ROTATE\\n' | ht logrotate add /var/log/twlog.log && grep -rq '/var/log/twlog.log' /etc/logrotate.d")?,
        "a rule is written",
    )?;
    need(
        &vm.sudo("printf 'UNDO\\n' | ht logrotate remove /var/log/twlog.log && ! grep -rq '/var/log/twlog.log' /etc/logrotate.d; r=$?; rm -f /var/log/twlog.log; exit $r")?,
        "the rule is taken back",
    )?;
    log.pass("logrotate");

    log.step("updates: the list is read and is valid JSON");
    need(
        &vm.sudo("ht updates list --json | python3 -c 'import json,sys; json.load(sys.stdin)'")?,
        "the update list is JSON",
    )?;
    log.pass("updates list");

    log.step("people: add with a key, switch off, switch on, delete with the folder");
    need(
        &vm.sudo("ssh-keygen -q -t ed25519 -N '' -f /tmp/twk && printf 'ADD\\n' | ht account add twuser --key \"$(cat /tmp/twk.pub)\" && id twuser && grep -q \"$(cut -d' ' -f2 /tmp/twk.pub)\" /home/twuser/.ssh/authorized_keys")?,
        "a person is added with their key",
    )?;
    need(
        &vm.sudo("printf 'LOCK\\n' | ht account lock twuser && chage -l twuser | grep 'Account expires' | grep -q 1970")?,
        "the account is switched off",
    )?;
    need(
        &vm.sudo("printf 'UNLOCK\\n' | ht account lock twuser --unlock && chage -l twuser | grep 'Account expires' | grep -q never")?,
        "the account is switched on again",
    )?;
    need(
        &vm.sudo("printf 'REMOVE\\n' | ht account remove twuser --home && ! id twuser 2>/dev/null && ! test -d /home/twuser")?,
        "the person and their folder are gone",
    )?;
    log.pass("people");

    log.step("updates: one harmless package is upgraded after the word UPGRADE");
    need(
        &vm.sudo(
            "apt-get update -qq >/dev/null; \
             p=$(apt list --upgradable 2>/dev/null | cut -d/ -f1 | grep -Ev '^(Listing|linux-|openssh|systemd|libc6|dbus|cloud-init|netplan|udev|libsystemd|grub|initramfs|apparmor|ufw|sudo|qemu)' | head -1); \
             if [ -z \"$p\" ]; then echo 'nothing harmless to upgrade'; exit 0; fi; \
             printf 'UPGRADE\\n' | ht updates apply --package \"$p\" && ! apt list --upgradable 2>/dev/null | grep -q \"^$p/\"",
        )?,
        "one package is upgraded and no longer waits",
    )?;
    log.pass("updates apply");

    log.step("netplan: read only, valid JSON, nothing changed");
    need(
        &vm.sudo("sum=$(find /etc/netplan -type f -exec sha256sum {} + 2>/dev/null | sort | sha256sum); ht netplan | python3 -c 'import json,sys; assert \"files\" in json.load(sys.stdin)' && [ \"$sum\" = \"$(find /etc/netplan -type f -exec sha256sum {} + 2>/dev/null | sort | sha256sum)\" ]")?,
        "netplan is read and not changed",
    )?;
    log.pass("netplan");
    Ok(())
}

/// The second step for SSH (key, then a code), end to end: the person really logs in with the
/// key and a code from `oathtool`, a wrong or missing code is refused, everyone else keeps
/// logging in by key, switching off puts every file back exactly, and an unconfirmed change is
/// undone by the systemd timer by itself.
fn totp(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    let ssh = "ssh -i /tmp/twp_key -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=20 -o NumberOfPasswordPrompts=1 twp@127.0.0.1";
    let with_code = |script: &str| {
        format!(
            "printf '#!/bin/sh\\noathtool --totp -b \"$(cat /tmp/twsecret)\"\\n' > /tmp/code.sh; \
             printf '#!/bin/sh\\necho 000000\\n' > /tmp/wrong.sh; chmod +x /tmp/code.sh /tmp/wrong.sh; {script}"
        )
    };

    log.step("totp: the module, a code generator, a person with a key, passwords off");
    need(
        &vm.sudo("apt-get update -qq >/dev/null; DEBIAN_FRONTEND=noninteractive apt-get install -y libpam-google-authenticator oathtool >/dev/null")?,
        "the module and oathtool are installed",
    )?;
    need(
        &vm.sudo("id twp >/dev/null 2>&1 || useradd -m -s /bin/bash twp; rm -f /tmp/twp_key /tmp/twp_key.pub; ssh-keygen -q -t ed25519 -N '' -f /tmp/twp_key -C twp; install -d -m 700 -o twp -g twp /home/twp/.ssh; install -m 600 -o twp -g twp /tmp/twp_key.pub /home/twp/.ssh/authorized_keys")?,
        "twp has a key",
    )?;
    need(
        &vm.sudo("printf 'PasswordAuthentication no\\n' > /etc/ssh/sshd_config.d/00-twtest-pw.conf && sshd -t && (systemctl reload ssh 2>/dev/null || systemctl reload sshd) && sshd -T > /tmp/sshd.T 2>&1; grep -q '^passwordauthentication no' /tmp/sshd.T || { echo 'sshd -t:'; sshd -t 2>&1; echo 'passwordauthentication lines:'; grep -i passwordauth /tmp/sshd.T; ls /etc/ssh/sshd_config.d; grep -ri passwordauth /etc/ssh/sshd_config.d /etc/ssh/sshd_config; exit 1; }")?,
        "passwords are off",
    )?;
    need(
        &vm.sudo(&format!("{ssh} -o BatchMode=yes true"))?,
        "twp logs in with the key alone",
    )?;
    need(
        &vm.sudo("cp /etc/pam.d/sshd /tmp/pam.orig")?,
        "the PAM file is kept for comparison",
    )?;

    log.step(
        "totp: switched on; key alone is not enough, a wrong code is refused, the right one works",
    );
    need(
        &vm.sudo("printf 'TOTP\\n' | ht totp enable twp > /tmp/twotp.out 2>&1; cat /tmp/twotp.out; sed -n 's/^Secret: //p' /tmp/twotp.out > /tmp/twsecret; test -s /tmp/twsecret && grep -q 'ht fix confirm' /tmp/twotp.out")?,
        "enable prints the secret and the confirm line",
    )?;
    need(
        &vm.sudo(&format!("! {ssh} -o BatchMode=yes true"))?,
        "the key alone is refused",
    )?;
    need(
        &vm.sudo(&with_code(&format!(
            "! SSH_ASKPASS=/tmp/wrong.sh SSH_ASKPASS_REQUIRE=force DISPLAY=none {ssh} true"
        )))?,
        "a wrong code is refused",
    )?;
    need(
        &vm.sudo(&with_code(&format!(
            "SSH_ASKPASS=/tmp/code.sh SSH_ASKPASS_REQUIRE=force DISPLAY=none {ssh} echo logged-in | grep -q logged-in"
        )))?,
        "the key and the right code log in",
    )?;
    log.pass("totp login");

    log.step("totp: confirmed from a new session, then switched off; every file is put back");
    need(
        &vm.sudo("id=$(grep -o 'confirm [0-9-]*' /tmp/twotp.out | head -1 | cut -d' ' -f2); printf 'ACCESS OK\\n' | ht fix confirm \"$id\" && ht totp status | grep -q '\"enabled\":true'")?,
        "the change is kept after the confirmation",
    )?;
    need(
        &vm.sudo(
            "printf 'UNDO\\n' | ht totp disable && ht totp status | grep -q '\"enabled\":false'",
        )?,
        "switched off",
    )?;
    need(
        &vm.sudo(&format!(
            "cmp /etc/pam.d/sshd /tmp/pam.orig && ! test -e /etc/ssh/sshd_config.d/00-hosttuner-totp.conf && ! test -e /home/twp/.google_authenticator && {ssh} -o BatchMode=yes true"
        ))?,
        "the PAM file is as before, the drop-in and the secret are gone, the key alone works again",
    )?;
    log.pass("totp off");

    log.step("totp: not confirmed; the timer undoes it by itself");
    need(
        &vm.sudo("printf 'TOTP\\n' | ht totp enable twp > /tmp/twotp2.out 2>&1; cat /tmp/twotp2.out; grep -q 'ht fix confirm' /tmp/twotp2.out && ht totp status | grep -q '\"enabled\":true'")?,
        "enabled again, not confirmed",
    )?;
    need(&vm.sudo("sleep 170")?, "waiting")?;
    need(&vm.sudo("sleep 170")?, "waiting")?;
    need(
        &vm.sudo(&format!(
            "sleep 20; cmp /etc/pam.d/sshd /tmp/pam.orig && ! test -e /etc/ssh/sshd_config.d/00-hosttuner-totp.conf && ht totp status | grep -q '\"enabled\":false' && {ssh} -o BatchMode=yes true"
        ))?,
        "the timer undid the unconfirmed change",
    )?;
    log.pass("totp auto-undo");

    log.step("totp: refused when it would be unsafe");
    need(
        &vm.sudo("rm -f /etc/ssh/sshd_config.d/00-twtest-pw.conf; printf 'PasswordAuthentication yes\\n' > /etc/ssh/sshd_config.d/00-twtest-pw.conf; (systemctl reload ssh 2>/dev/null || systemctl reload sshd); out=$(printf 'TOTP\\n' | ht totp enable twp 2>&1); echo \"$out\" | grep -q 'password login over SSH is on'; r=$?; rm -f /etc/ssh/sshd_config.d/00-twtest-pw.conf; (systemctl reload ssh 2>/dev/null || systemctl reload sshd); exit $r")?,
        "it refuses while passwords are on",
    )?;
    log.pass("totp refusals");
    Ok(())
}

/// A baseline, then a new user is told in words.
fn drift_checks(vm: &Vm, log: &mut Log) -> Result<()> {
    log.step("drift: a baseline, then a new user and a new port are told in words");
    need(
        &vm.sudo("printf 'BASELINE\\n' | ht drift save")?,
        "baseline saved",
    )?;
    need(
        &vm.sudo("ht drift status | grep -q '\"added\":\\[\\]'")?,
        "no changes right after the baseline",
    )?;
    need(
        &vm.sudo("useradd -M driftuser && ht drift status | grep -q 'New user: driftuser'; r=$?; userdel driftuser; exit $r")?,
        "a new user is told as New user",
    )?;
    need(
        &vm.sudo("cp /etc/ssh/sshd_config /tmp/twsshd.bak && echo '# drift test' >> /etc/ssh/sshd_config && ht drift status | grep -q 'File changed: /etc/ssh/sshd_config'; r=$?; cp /tmp/twsshd.bak /etc/ssh/sshd_config; exit $r")?,
        "a changed watched file is told by its path",
    )?;
    need(
        &vm.sudo("cp /bin/true /tmp/twsuid && chmod 4755 /tmp/twsuid && ht drift status | grep -q \"New program that runs with its owner's rights: /tmp/twsuid\"; r=$?; rm -f /tmp/twsuid; exit $r")?,
        "a new set-uid program is told",
    )?;
    need(
        &vm.sudo("ht drift status | grep -q '\"added\":\\[\\]'")?,
        "nothing is left over after the test files are put back",
    )?;
    log.pass("drift");
    Ok(())
}

/// Only the drift part, for a quicker run.
fn drift(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    drift_checks(vm, log)
}

/// The two timers (history and alerts) on a real systemd as root: the units start, their services
/// finish without error inside the sandbox, files appear where they should, and switching off
/// removes what was made.
fn watch(vm: &Vm, log: &mut Log) -> Result<()> {
    log.step("install ht, switch the history on, run its service once");
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    need(
        &vm.sudo("rm -rf /var/lib/hosttuner /etc/hosttuner")?,
        "clean start",
    )?;
    need(&vm.sudo("printf 'TREND\\n' | ht trend on")?, "history on")?;
    need(
        &vm.sudo("systemctl is-active tunewright-trend.timer")?,
        "history timer is active",
    )?;
    need(
        &vm.sudo("grep -q ProtectSystem=strict /etc/systemd/system/tunewright-trend.service")?,
        "history service is sandboxed",
    )?;
    need(
        &vm.sudo("systemctl start tunewright-trend.service && test \"$(systemctl show -p Result --value tunewright-trend.service)\" = success && test -s /var/lib/hosttuner/trend.csv")?,
        "history service ran under the sandbox and wrote its file",
    )?;
    log.pass("history timer and sandboxed service");

    log.step("alerts: strict sandbox without e-mail, light sandbox with e-mail");
    let set = |json: &str| format!("printf '%s\\nALERTS\\n' '{json}' | ht alerts set");
    need(
        &vm.sudo(&set(
            r#"{"telegram_token":"123456:abcdef","telegram_chat":"1","minutes":5}"#,
        ))?,
        "alerts on with Telegram",
    )?;
    need(
        &vm.sudo("systemctl is-active tunewright-alerts.timer && grep -q NoNewPrivileges=yes /etc/systemd/system/tunewright-alerts.service && stat -c %a /etc/hosttuner/notify.toml | grep -qx 600")?,
        "alerts timer active, strict sandbox, secret file mode 600",
    )?;
    need(
        &vm.sudo("systemctl start tunewright-alerts.service; journalctl -u tunewright-alerts.service --no-pager > /tmp/alerts.log; cat /tmp/alerts.log | tail -5; ! grep -Eiq 'read-only file system|permission denied|operation not permitted' /tmp/alerts.log && grep -q 'Not delivered' /tmp/alerts.log")?,
        "alerts service reached the sending step inside the strict sandbox (the fake token is refused, which is expected)",
    )?;
    need(
        &vm.sudo(&set(r#"{"email":"root@localhost","minutes":5}"#))?,
        "alerts on with e-mail",
    )?;
    need(
        &vm.sudo("! grep -q ProtectSystem /etc/systemd/system/tunewright-alerts.service && grep -q ProtectKernelTunables=yes /etc/systemd/system/tunewright-alerts.service")?,
        "e-mail gets the light sandbox",
    )?;
    log.pass("alerts timer, both sandboxes");

    drift_checks(vm, log)?;

    log.step("switch both off");
    need(
        &vm.sudo("printf 'ALERTS\\n' | ht alerts off")?,
        "alerts off",
    )?;
    need(&vm.sudo("printf 'TREND\\n' | ht trend off")?, "history off")?;
    need(
        &vm.sudo("! test -e /etc/systemd/system/tunewright-alerts.timer && ! systemctl is-active --quiet tunewright-trend.timer")?,
        "timers are gone",
    )?;
    log.pass("both switched off");
    Ok(())
}

fn swappiness(vm: &Vm) -> Result<String> {
    Ok(vm.sudo("sysctl -n vm.swappiness")?.stdout.trim().to_owned())
}

fn smoke(vm: &Vm, log: &mut Log) -> Result<()> {
    log.step(
        "install the freshly built ht and run scan, bench, plan, apply, bench --after, rollback",
    );
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    need(
        &vm.sudo("sysctl -w vm.swappiness=60 >/dev/null")?,
        "set swappiness 60",
    )?;
    need(&vm.sudo("ht scan >/dev/null")?, "ht scan")?;
    need(
        &vm.sudo("echo MEASURE | ht bench --cpu-only >/dev/null")?,
        "baseline",
    )?;
    need_has(
        &vm.sudo("ht plan low-latency")?,
        "vm.swappiness: 60 → 10",
        "plan",
    )?;
    let apply = vm.sudo("printf 'APPLY\\n' | ht apply low-latency")?;
    need(&apply, "apply")?;
    let id = id_after(&apply.stdout, "sudo ht rollback ")?;
    ensure!(swappiness(vm)? == "10", "swappiness was not applied");
    need(
        &vm.sudo("echo MEASURE | ht bench --cpu-only --after >/dev/null")?,
        "after",
    )?;
    need(&vm.sudo(&format!("ht rollback {id}"))?, "rollback")?;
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
    let name = format!("HostTuner-{version}-linux-TUI-x86_64");
    let file = PathBuf::from("dist").join(&name);
    ensure!(
        file.exists(),
        "dist/{name} is missing; run cargo xtask release first"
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
    need(
        &vm.sudo(&format!(
            "install -m 0755 /home/twtest/rel/{name} /usr/local/bin/ht && rm -rf /var/lib/hosttuner"
        ))?,
        "install",
    )?;
    need_has(
        &vm.run_plain("ht --version")?,
        &format!("ht {version}"),
        "version",
    )?;
    need(&vm.run_plain("ht scan >/dev/null")?, "scan")?;
    need_has(
        &vm.run_plain("ht plan low-latency")?,
        "vm.swappiness",
        "plan",
    )?;
    need_has(&vm.sudo("ht audit")?, "SECURITY AUDIT", "audit")?;
    need_has(
        &vm.run_plain("ht fix list")?,
        "ssh-root-login-off",
        "fix list",
    )?;
    need_has(&vm.sudo("ht kernel check")?, "KERNEL CHECK", "kernel check")?;
    need_has(
        &vm.run_plain("ht kernel template low-latency")?,
        "CONFIG_PREEMPT",
        "kernel template",
    )?;
    log.pass("read-only commands");
    need(
        &vm.sudo("sysctl -w vm.swappiness=60 >/dev/null")?,
        "swappiness 60",
    )?;
    need(
        &vm.sudo("echo MEASURE | ht bench --cpu-only >/dev/null")?,
        "baseline",
    )?;
    let apply = vm.sudo("printf 'APPLY\\n' | ht apply low-latency")?;
    need(&apply, "apply")?;
    let id = id_after(&apply.stdout, "sudo ht rollback ")?;
    ensure!(swappiness(vm)? == "10", "not applied");
    need(
        &vm.sudo("echo MEASURE | ht bench --cpu-only --after >/dev/null")?,
        "after",
    )?;
    need(
        &vm.sudo("ht report --format markdown | grep . >/dev/null")?,
        "report",
    )?;
    need(
        &vm.sudo(&format!("ht rollback {id} >/dev/null"))?,
        "rollback",
    )?;
    ensure!(swappiness(vm)? == "60", "not restored");
    need(
        &vm.sudo(
            "test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf && rm -rf /var/lib/hosttuner",
        )?,
        "file removed",
    )?;
    log.pass("measure, apply, report, rollback with the released binary");
    let guest_sum = vm.sudo("sha256sum /usr/local/bin/ht")?.stdout;
    let guest_sum = guest_sum.split_whitespace().next().unwrap_or("").to_owned();
    ensure!(
        guest_sum == host_sha256(&file)?,
        "the file in the guest differs from dist/{name}"
    );
    log.line(&format!(
        "{guest_sum}  /usr/local/bin/ht (identical to dist/{name})"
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
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    let root_file = "/etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf";
    let pw_file = "/etc/ssh/sshd_config.d/00-tunewright-ssh-password-off.conf";
    log.step("1 prepare weak settings; refusal without key-login evidence");
    need(
        &vm.sudo("rm -rf /var/lib/hosttuner /etc/ssh/sshd_config.d/00-tunewright-* /etc/ssh/sshd_config.d/00-aaa.conf; printf 'PermitRootLogin yes\\nPasswordAuthentication yes\\nKbdInteractiveAuthentication yes\\n' >/etc/ssh/sshd_config.d/10-test.conf; systemctl reload ssh 2>/dev/null || systemctl reload sshd")?,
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
    let audit = vm.sudo("ht audit")?;
    need_has(
        &audit,
        "ht fix preview ssh-root-login-off",
        "audit offers the root fix",
    )?;
    need_has(
        &audit,
        "ht fix preview ssh-password-off",
        "audit offers the password fix",
    )?;
    need_has(
        &vm.sudo("ht fix preview ssh-password-off")?,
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
        "sleep 3; journalctl --rotate; journalctl --vacuum-time=1s >/dev/null 2>&1; sleep 2; printf 'APPLY\\nKEY LOGIN OK\\n' | ht fix apply ssh-password-off",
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
        &vm.sudo("echo NO | ht fix apply ssh-root-login-off")?,
        "apply without APPLY",
    )?;
    need_fail(
        &vm.sudo("printf 'APPLY\\nnope\\n' | ht fix apply ssh-password-off")?,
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
    let conflict = vm.sudo("echo APPLY | ht fix apply ssh-root-login-off")?;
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
        &vm.sudo("echo APPLY | ht fix apply ssh-root-login-off")?,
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
    let a_out = vm.sudo("echo APPLY | ht fix apply ssh-root-login-off")?;
    need(&a_out, "apply root fix")?;
    let a = id_after(&a_out.stdout, "ht fix confirm ")?;
    let b_out = vm.sudo("printf 'APPLY\\nKEY LOGIN OK\\n' | ht fix apply ssh-password-off")?;
    need(&b_out, "apply password fix")?;
    let b = id_after(&b_out.stdout, "ht fix confirm ")?;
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
        &vm.sudo(&format!("echo wrong | ht fix confirm {b}"))?,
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
        &vm.sudo(&format!("echo 'ACCESS OK' | ht fix confirm {b}"))?,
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
    need(&vm.sudo(&format!("for i in $(seq 1 20); do grep -q rolled_back /var/lib/hosttuner/fixes/{a}.json && exit 0; sleep 1; done; exit 1"))?, "journal state rolled_back")?;
    ensure!(
        sshd(vm, "passwordauthentication")? == "no",
        "the confirmed fix was undone too"
    );
    need_fail(
        &vm.sudo(&format!("echo 'ACCESS OK' | ht fix confirm {a}"))?,
        "late confirm",
    )?;
    need_fail(
        &vm.sudo(&format!(
            "systemctl list-unit-files | grep >/dev/null tunewright-fix-{a}"
        ))?,
        "timer units cleaned",
    )?;
    log.pass("timer undid only the unconfirmed fix");
    need(
        &vm.sudo(&format!("ht fix rollback {b}"))?,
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

    fix_extra(vm, log)
}

/// The firewall and automatic-updates fixes (also run alone as mode `fix-extra`).
fn fix_extra(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    log.step(
        "6 firewall: apply, keep access, confirm, undo; then the timer undoes an unconfirmed one",
    );
    let have = vm.sudo("test -x /usr/sbin/ufw || (apt-get update -q >/dev/null 2>&1; apt-get install -y -q ufw >/dev/null 2>&1; test -x /usr/sbin/ufw)")?;
    if !have.ok() {
        log.line("SKIPPED: ufw is not installed in the guest and could not be installed");
    } else {
        need(
            &vm.sudo("ufw --force reset >/dev/null; ufw disable >/dev/null; ufw status | grep >/dev/null inactive")?,
            "start with ufw off",
        )?;
        need_has(
            &vm.sudo("ht fix preview firewall-ufw")?,
            "allow 22/tcp",
            "preview lists SSH",
        )?;
        need_fail(
            &vm.sudo("echo NO | ht fix apply firewall-ufw")?,
            "apply without APPLY",
        )?;
        let out = vm.sudo("echo APPLY | ht fix apply firewall-ufw")?;
        need(&out, "apply firewall")?;
        let f = id_after(&out.stdout, "ht fix confirm ")?;
        need(
            &vm.sudo("ufw status | grep >/dev/null 'Status: active'")?,
            "ufw is active",
        )?;
        need_has(
            &vm.run_plain("echo ssh-through-firewall-ok")?,
            "ssh-through-firewall-ok",
            "a NEW ssh login works with the firewall on",
        )?;
        need(
            &vm.sudo(&format!("echo 'ACCESS OK' | ht fix confirm {f}"))?,
            "confirm firewall",
        )?;
        need(
            &vm.sudo(&format!("ht fix rollback {f}"))?,
            "rollback firewall",
        )?;
        need(
            &vm.sudo("ufw status | grep >/dev/null inactive")?,
            "ufw off after rollback",
        )?;
        need(
            &vm.sudo("ufw show added | grep >/dev/null 'allow 22/tcp'; test $? -ne 0")?,
            "added rules removed",
        )?;
        // Unconfirmed: the timer must switch it off by itself.
        need(
            &vm.sudo("echo APPLY | ht fix apply firewall-ufw")?,
            "apply firewall again",
        )?;
        let start = Instant::now();
        while vm
            .sudo("ufw status | grep >/dev/null 'Status: active'")?
            .ok()
            && start.elapsed() < Duration::from_secs(480)
        {
            std::thread::sleep(Duration::from_secs(5));
        }
        need(
            &vm.sudo("ufw status | grep >/dev/null inactive")?,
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
    let have = vm.sudo("test -x /usr/bin/unattended-upgrade || (apt-get update -q >/dev/null 2>&1; apt-get install -y -q unattended-upgrades >/dev/null 2>&1; test -x /usr/bin/unattended-upgrade)")?;
    if !have.ok() {
        log.line(
            "SKIPPED: unattended-upgrades is not installed in the guest and could not be installed",
        );
    } else {
        need(&vm.sudo("rm -f /etc/apt/apt.conf.d/20auto-upgrades; printf 'APT::Periodic::Unattended-Upgrade \"0\";\n' >/etc/apt/apt.conf.d/20auto-upgrades")?, "start with updates off")?;
        let out = vm.sudo("echo APPLY | ht fix apply auto-updates-on")?;
        need(&out, "apply auto-updates")?;
        let u = id_after(
            out.stdout.split("Applied.").nth(1).unwrap_or(""),
            "ht fix rollback ",
        )?;
        need(
            &vm.sudo(
                "apt-config dump | grep >/dev/null 'APT::Periodic::Unattended-Upgrade \"1\"'",
            )?,
            "apt really uses the new value",
        )?;
        need(
            &vm.sudo(&format!("ht fix rollback {u}"))?,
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
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    let ht = |s: &str| vm.sudo(s);
    let grub_next =
        || -> Result<bool> { Ok(ht("grub-editenv list | grep >/dev/null '^next_entry=.'")?.ok()) };
    let saved = || -> Result<String> {
        Ok(ht("grub-editenv list | grep ^saved_entry= || true")?
            .stdout
            .trim()
            .to_owned())
    };

    log.step("1 install a second distribution kernel and set up grub like an administrator would");
    need(&ht("rm -rf /var/lib/hosttuner")?, "clean state")?;
    let old = ht("uname -r")?.stdout.trim().to_owned();
    need(
        &ht("DEBIAN_FRONTEND=noninteractive apt-get update -qq >/dev/null 2>&1")?,
        "apt update",
    )?;
    let pattern = if ht(". /etc/os-release; [ \"$ID\" = ubuntu ]")?.ok() {
        "^linux-image-[0-9][0-9.]*-[0-9]+-generic$"
    } else {
        "^linux-image-[0-9][0-9.]*\\+deb[0-9]+-amd64$"
    };
    let found = ht(&format!(
        "apt-cache search --names-only '{pattern}' | awk '{{print $1}}' | sed 's/^linux-image-//' | grep -vx '{old}' | sort -V | head -1"
    ))?;
    let cand = found.stdout.trim().to_owned();
    ensure!(!cand.is_empty(), "no second kernel found in the archive");
    log.line(&format!("old={old} candidate={cand}"));
    need(
        &ht(&format!(
            "DEBIAN_FRONTEND=noninteractive apt-get install -y -qq linux-image-{cand} >/var/tmp/apt.log 2>&1 || {{ tail -5 /var/tmp/apt.log; exit 1; }}"
        ))?,
        "install the second kernel",
    )?;
    need(
        &ht(&format!(
            "test -e /boot/vmlinuz-{cand} -a -e /boot/initrd.img-{cand}"
        ))?,
        "kernel files present",
    )?;
    need(
        &ht(
            "sed -i 's/^GRUB_DEFAULT=.*/GRUB_DEFAULT=saved/' /etc/default/grub; grep -q '^GRUB_DEFAULT=saved' /etc/default/grub || echo GRUB_DEFAULT=saved >>/etc/default/grub; update-grub >/dev/null 2>&1 && (grub-set-default 0 2>/dev/null; true)",
        )?,
        "grub setup",
    )?;
    let check = ht("ht kernel check")?;
    need_has(&check, "available", "one-time trial boot available")?;
    need_has(&check, "hangs later", "limits are listed")?;
    need(
        &ht("echo MEASURE | ht bench --cpu-only >/dev/null")?,
        "baseline on the old kernel",
    )?;
    // Test seam: a real package writes this state through `ht kernel install` (unit-tested).
    need(
        &ht(&format!(
            "mkdir -p /var/lib/hosttuner/kernel && printf '{{\"candidate\":\"{cand}\",\"state\":\"installed\",\"previous_default\":null,\"trial_entry\":null,\"trial_requested_unix\":0}}' >/var/lib/hosttuner/kernel/state.json"
        ))?,
        "candidate state",
    )?;
    let before = saved()?;
    log.pass("second kernel installed, baseline taken");

    log.step("2 trial boot is one-time: arm, reboot into the candidate, reboot again and land on the old kernel");
    need_fail(
        &ht(&format!("echo NO | ht kernel trial {cand}"))?,
        "arm without TRIAL BOOT",
    )?;
    need(
        &ht(&format!("echo 'TRIAL BOOT' | ht kernel trial {cand}"))?,
        "arm the trial",
    )?;
    ensure!(grub_next()?, "next_entry was not set");
    ensure!(saved()? == before, "the trial changed the default");
    vm.reboot_and_wait()?;
    ensure!(
        ht("uname -r")?.stdout.trim() == cand,
        "the candidate did not boot"
    );
    ensure!(
        !grub_next()?,
        "next_entry is still set after the trial boot"
    );
    need_has(&ht("ht kernel status")?, &cand, "status")?;
    log.pass("booted the candidate once");
    vm.reboot_and_wait()?;
    ensure!(
        ht("uname -r")?.stdout.trim() == old,
        "no fallback to the old kernel"
    );
    log.pass("second boot fell back to the old default kernel");
    need(
        &ht(&format!("echo 'TRIAL BOOT' | ht kernel trial {cand}"))?,
        "re-arm",
    )?;

    log.step("3 promote is refused without a measurement on the candidate");
    vm.reboot_and_wait()?;
    ensure!(
        ht("uname -r")?.stdout.trim() == cand,
        "not on the candidate"
    );
    let early = ht("printf 'MAKE DEFAULT\\n' | ht kernel promote")?;
    need_fail(&early, "promote without a measurement")?;
    need_has(&early, "No before/after", "refusal text")?;
    ensure!(saved()? == before, "the default changed");
    let mut promotable = false;
    for attempt in 1..=3 {
        need(
            &ht("echo MEASURE | ht kernel measure --cpu-only >/var/tmp/measure.txt 2>&1")?,
            "measure on the candidate",
        )?;
        let verdict = ht("printf 'x\\n' | ht kernel promote")?;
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
        &ht("printf 'nope\\n' | ht kernel promote")?,
        "promote without MAKE DEFAULT",
    )?;
    if promotable {
        need(&ht("echo 'MAKE DEFAULT' | ht kernel promote")?, "promote")?;
        ensure!(saved()?.contains(&cand), "the default is not the candidate");
        log.pass("promoted after measurement and typed consent");
    } else {
        log.line("NOTE: every measurement was worse in the VM; the gate refused promotion (expected behaviour)");
    }
    vm.reboot_and_wait()?;
    if promotable {
        ensure!(
            ht("uname -r")?.stdout.trim() == cand,
            "the promoted kernel did not boot by default"
        );
        need(&ht("echo 'REVERT KERNEL' | ht kernel revert")?, "revert")?;
        ensure!(saved()? == before, "revert did not restore the default");
        log.pass("revert restored the previous default");
        vm.reboot_and_wait()?;
        ensure!(
            ht("uname -r")?.stdout.trim() == old,
            "not back on the old kernel after revert"
        );
        log.pass("back on the old kernel after revert");
    } else {
        need(&ht("ht kernel abandon")?, "abandon")?;
        ensure!(!grub_next()?, "abandon left next_entry");
        log.pass("abandon");
    }
    Ok(())
}

const BASELINE: &str = "/var/lib/hosttuner/benchmarks/baseline.json";
const SWAP_CONF: &str = "/etc/sysctl.d/91-tunewright-low-latency.conf";

/// `ht run`: the full guided path, refusals and the rollback, with typed consent words.
fn run_path(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    need(
        &vm.sudo("rm -rf /var/lib/hosttuner; sysctl -w vm.swappiness=60 >/dev/null")?,
        "start state",
    )?;

    log.step("1 without root: refused, nothing changes");
    let out = vm.run_plain("ht run --profile low-latency --cpu-only </dev/null")?;
    need_fail(&out, "run without root")?;
    need_has(&out, "sudo", "sudo hint")?;
    log.pass("refused without root");

    log.step("2 declining the measurement: no load starts");
    let out = vm.sudo("printf 'no\\n' | ht run --profile low-latency --cpu-only")?;
    need_fail(&out, "a refusal must not count as success")?;
    need_has(&out, "Step 3 of 9", "measurement step shown")?;
    need(
        &vm.sudo(&format!("test ! -e {BASELINE}"))?,
        "no baseline without consent",
    )?;
    ensure!(swappiness(vm)? == "60", "swappiness changed");
    log.pass("declined measurement");

    log.step("3 declining consent: no changes");
    let out = vm.sudo("printf 'MEASURE\\nno\\n' | ht run --profile low-latency --cpu-only")?;
    need_fail(&out, "a refusal must not count as success")?;
    need_has(&out, "Step 5 of 9", "consent step shown")?;
    need_has(&out, "What the words mean", "glossary shown")?;
    ensure!(
        swappiness(vm)? == "60",
        "swappiness changed without consent"
    );
    need(
        &vm.sudo(&format!("test ! -e {SWAP_CONF}"))?,
        "no file without consent",
    )?;
    log.pass("declined consent");

    log.step("4 full path with rollback");
    let out = vm.sudo("printf 'MEASURE\\nAPPLY\\nMEASURE\\nROLLBACK\\n' | ht run --profile low-latency --cpu-only")?;
    need(&out, "full path")?;
    for n in 1..=9 {
        need_has(&out, &format!("Step {n} of 9"), &format!("step {n}"))?;
    }
    for (needle, what) in [
        ("BASELINE", "baseline chart"),
        ("BEFORE / AFTER", "before/after chart"),
        ("SERVER OPTIMIZATION ANALYSIS", "analysis text"),
        ("Recommendation:", "recommendation"),
        ("Not verified: this server is virtual", "VM caveat"),
        (
            "was cancelled. The previous values were restored",
            "rollback confirmation",
        ),
    ] {
        need_has(&out, needle, what)?;
    }
    ensure!(swappiness(vm)? == "60", "swappiness did not return");
    need(
        &vm.sudo(&format!("test ! -e {SWAP_CONF}"))?,
        "settings file removed",
    )?;
    log.pass("full path and rollback");

    log.step("5 keep, then manual rollback");
    let out = vm.sudo(
        "printf 'MEASURE\\nAPPLY\\nMEASURE\\nKEEP\\n' | ht run --profile low-latency --cpu-only",
    )?;
    need(&out, "KEEP path")?;
    ensure!(swappiness(vm)? == "10", "the setting did not stay");
    let id = id_after(&out.stdout, "sudo ht rollback ")?;
    need(&vm.sudo(&format!("ht rollback {id}"))?, "manual rollback")?;
    ensure!(
        swappiness(vm)? == "60",
        "manual rollback did not restore the value"
    );
    log.pass("keep and manual rollback");

    log.step("6 diagnostics only, and the file-server alias");
    need_has(
        &vm.sudo("ht run --profile common --cpu-only </dev/null")?,
        "no changes will be made",
        "common changes nothing",
    )?;
    let out = vm.sudo("printf 'MEASURE\\n' | ht run --profile file-server --cpu-only")?;
    ensure!(
        out.text().contains("File") || out.text().contains("files"),
        "file-server alias did not work"
    );
    ensure!(swappiness(vm)? == "60", "file-server changed swappiness");
    log.pass("diagnostics only and alias");
    Ok(())
}

const PRESSURE: &str = r#"import socket,time
s=socket.socket()
s.bind(('127.0.0.1',18443))
s.listen(65535)
clients=[]
while True:
    c=socket.socket()
    c.setblocking(False)
    c.connect_ex(('127.0.0.1',18443))
    clients.append(c)
    if len(clients)>320:
        clients.pop(150).close()
    time.sleep(.004)
"#;

/// Settings that need evidence, apply through a reboot, foreign files, TuneD, separate consent, mid-package failure.
fn profiles(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    let virt = vm.sudo("systemd-detect-virt")?;
    ensure!(
        ["qemu", "kvm"].contains(&virt.stdout.trim()),
        "this test runs only in a disposable QEMU guest"
    );

    log.step("1 listen backlog: apply with a full queue, confirm, survive a reboot, roll back");
    need(
        &vm.sudo(&format!(
            "rm -rf /var/lib/hosttuner /var/lib/tw-test; mkdir -p /var/lib/tw-test; cd /var/lib/tw-test; cat /proc/sys/kernel/random/boot_id >boot; sysctl -w net.core.somaxconn=128 vm.swappiness=60 >/dev/null; echo MEASURE | ht bench --cpu-only >/dev/null; cat >pressure.py <<'PY'\n{PRESSURE}PY\nsystemd-run --quiet --unit=tw-pressure /usr/bin/python3 /var/lib/tw-test/pressure.py; sleep 3"
        ))?,
        "start the full-queue listener",
    )?;
    let out = vm.sudo("cd /var/lib/tw-test; printf 'APPLY\\n' | ht apply web")?;
    need(&out, "apply web")?;
    let id = id_after(&out.stdout, "sudo ht confirm ")?;
    need(
        &vm.sudo(&format!("ht confirm {id}; systemctl stop tw-pressure"))?,
        "confirm",
    )?;
    need(
        &vm.sudo("test \"$(sysctl -n net.core.somaxconn)\" = 4096 && cat /etc/sysctl.d/90-tunewright-web-listen-backlog.conf; sync")?,
        "value and file after apply",
    )?;
    vm.reboot_and_wait()?;
    need(
        &vm.sudo("for i in $(seq 1 60); do systemctl is-active --quiet systemd-sysctl.service && break; sleep 2; done; test \"$(cat /proc/sys/kernel/random/boot_id)\" != \"$(cat /var/lib/tw-test/boot)\"")?,
        "the guest really rebooted",
    )?;
    need(
        &vm.sudo(&format!(
            "echo \"somaxconn=$(sysctl -n net.core.somaxconn)\"; ls /etc/systemd/system/ | grep tunewright; grep '\"state\"' /var/lib/hosttuner/transactions/{id}.json; systemctl status systemd-sysctl.service --no-pager | tail -5; test \"$(sysctl -n net.core.somaxconn)\" = 4096 && test ! -e /etc/systemd/system/tunewright-rollback-{id}.timer && grep -q '\"state\": \"confirmed\"' /var/lib/hosttuner/transactions/{id}.json"
        ))?,
        "setting survived the reboot, timer gone, state confirmed",
    )?;
    need(
        &vm.sudo(&format!("ht rollback {id}; test \"$(sysctl -n net.core.somaxconn)\" = 128 && test ! -e /etc/sysctl.d/90-tunewright-web-listen-backlog.conf"))?,
        "rollback after the reboot",
    )?;
    log.pass("confirm, reboot and rollback");

    // Test inputs prepared on the host.
    let tmp = std::env::temp_dir().join(format!("tw-xtask-{}", std::process::id()));
    fs::create_dir_all(&tmp)?;
    let fault = tmp.join("fault.so");
    let gcc = Command::new("gcc")
        .args(["-shared", "-fPIC", "-O2", "-o"])
        .arg(&fault)
        .args(["tests/fail-scheduler.c", "-ldl"])
        .status()?;
    ensure!(gcc.success(), "could not build tests/fail-scheduler.c");
    vm.push(&fault, "/tmp/fault.so", "0755")?;
    let reboot_profile = tmp.join("reboot-test.toml");
    fs::write(
        &reboot_profile,
        fs::read_to_string("profiles/low-latency.toml")?
            .replace("reboot_required = false", "reboot_required = true"),
    )?;
    vm.push(
        &reboot_profile,
        "/etc/hosttuner/profiles/reboot-test.toml",
        "0644",
    )?;
    let _ = fs::remove_dir_all(&tmp);
    let file = "/etc/sysctl.d/91-tunewright-low-latency.conf";

    log.step("2 a foreign sysctl file wins: the plan reports it and nothing is applied");
    need(
        &vm.sudo("cd /var/lib/tw-test; sysctl -w vm.swappiness=60 >/dev/null; echo MEASURE | ht bench --cpu-only >/dev/null")?,
        "fresh baseline",
    )?;
    need(
        &vm.sudo(&format!("test ! -e {file} && test ! -e /etc/sysctl.d/98-other.conf && echo '-vm/swappiness = 40' >/etc/sysctl.d/98-other.conf && sha256sum /etc/sysctl.d/98-other.conf >/var/lib/tw-test/other.sha"))?,
        "foreign file",
    )?;
    need_has(
        &vm.sudo("ht plan low-latency")?,
        "98-other.conf",
        "conflict named in the plan",
    )?;
    let _ = vm.sudo("printf 'APPLY\\n' | ht apply low-latency")?;
    ensure!(
        swappiness(vm)? == "60",
        "swappiness changed despite the foreign file"
    );
    need(
        &vm.sudo(&format!("test ! -e {file} && sha256sum -c /var/lib/tw-test/other.sha >/dev/null; rm -f /etc/sysctl.d/98-other.conf"))?,
        "own file absent, foreign file untouched",
    )?;
    log.pass("foreign sysctl file respected");

    log.step("3 an active TuneD unit stops all changes");
    need(
        &vm.sudo("systemd-run --quiet --unit=tuned.service --collect /usr/bin/sleep 120")?,
        "stand-in unit",
    )?;
    let plan = vm.sudo("ht plan low-latency")?;
    need_has(&plan, "TuneD", "TuneD named")?;
    need_has(&plan, "Apply (0)", "nothing to apply")?;
    need(
        &vm.sudo("systemctl stop tuned.service")?,
        "stop the stand-in",
    )?;
    log.pass("TuneD unit detection");

    log.step("4 a profile that needs a reboot requires separate consent");
    let declined = vm.sudo("printf 'APPLY\\n' | ht apply reboot-test")?;
    need_fail(&declined, "apply without the reboot word")?;
    need_has(&declined, "No separate consent", "refusal text")?;
    ensure!(swappiness(vm)? == "60", "changed without reboot consent");
    need(
        &vm.sudo(&format!("test ! -e {file}"))?,
        "no file without reboot consent",
    )?;
    need(
        &vm.sudo("printf 'APPLY\\nWITH REBOOT\\n' | ht apply reboot-test >/dev/null")?,
        "apply with both words",
    )?;
    ensure!(swappiness(vm)? == "10", "not applied with consent");
    need(&vm.sudo("ht rollback latest")?, "rollback")?;
    log.pass("separate consent for reboot settings");

    log.step("5 a failure in the middle of a package restores the original state");
    // Step 2 applies the disk schedulers: put them back to `none`, or there is no write to fail.
    need(
        &vm.sudo("for f in /sys/block/vd*/queue/scheduler; do echo none >$f || exit 1; done")?,
        "schedulers reset",
    )?;
    need(
        &vm.sudo(&format!(
            "snap(){{ cat /proc/sys/vm/swappiness /sys/block/vd*/queue/scheduler; }}; snap >/tmp/before; printf 'APPLY\\n' | LD_PRELOAD=/tmp/fault.so ht apply low-latency >/tmp/fault 2>&1 && exit 1; grep -qF 'The original state was restored' /tmp/fault && grep -q 'queue/scheduler' /tmp/fault && snap >/tmp/after && cmp /tmp/before /tmp/after && test ! -e {file}"
        ))?,
        "mid-package failure is fully undone",
    )?;
    log.pass("mid-package rollback");
    need(
        &vm.sudo("rm -f /etc/hosttuner/profiles/reboot-test.toml /tmp/fault.so")?,
        "cleanup",
    )?;
    Ok(())
}

/// Mock Ethereum clients in the guest. No real keys, no real network.
fn node(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    let tmp = std::env::temp_dir().join(format!("tw-xtask-node-{}", std::process::id()));
    fs::create_dir_all(&tmp)?;
    let so = tmp.join("trace-open.so");
    let gcc = Command::new("gcc")
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .arg(&so)
        .args(["tests/trace-open.c", "-ldl"])
        .status()?;
    ensure!(gcc.success(), "could not build tests/trace-open.c");
    vm.push(&so, "/tmp/trace-open.so", "0755")?;
    let _ = fs::remove_dir_all(&tmp);
    vm.push(
        Path::new("crates/xtask/guest/geth.py"),
        "/opt/tw-mock/bin/geth",
        "0755",
    )?;
    vm.push(
        Path::new("crates/xtask/guest/lighthouse.py"),
        "/opt/tw-mock/bin/lighthouse",
        "0755",
    )?;
    need(
        &vm.sudo("rm -rf /var/lib/eth /var/lib/hosttuner; mkdir -p /var/lib/eth/geth/keystore /var/lib/eth/lh/validators; echo CANARY-PRIVATE-KEY >/var/lib/eth/geth/keystore/UTC--canary; echo CANARY-PRIVATE-KEY >/var/lib/eth/lh/validators/voting-keystore.json; sysctl -w vm.swappiness=60 >/dev/null")?,
        "canary key files",
    )?;
    let start_mocks = |flag: &str| -> Result<()> {
        let script = format!(
            "pkill -f /opt/tw-mock/bin/ 2>/dev/null; sleep 1; setsid /opt/tw-mock/bin/geth {flag} --datadir /var/lib/eth/geth --http --http.port 8545 --password=hunter2 >/dev/null 2>&1 & setsid /opt/tw-mock/bin/lighthouse bn --network sepolia --datadir=/var/lib/eth/lh --http --http-port 5052 --validators-dir /var/lib/eth/lh/validators >/dev/null 2>&1 & for i in $(seq 30); do ss -ltn | grep >/dev/null 127.0.0.1:8545 && ss -ltn | grep >/dev/null 127.0.0.1:5052 && exit 0; sleep 1; done; exit 1"
        );
        need(&vm.sudo(&script)?, "mock clients did not start")
    };
    start_mocks("--sepolia")?;

    log.step("1 read-only node check finds clients and never touches key paths");
    let out = vm.sudo("rm -f /tmp/trace.log; TW_TRACE_FILE=/tmp/trace.log LD_PRELOAD=/tmp/trace-open.so ht node --network testnet 2>&1")?;
    need(&out, "ht node")?;
    for (needle, what) in [
        ("geth (execution)", "geth detected"),
        ("lighthouse (consensus)", "lighthouse detected"),
    ] {
        need_has(&out, needle, what)?;
    }
    let text = out.text();
    ensure!(
        text.contains("[live] geth") && text.contains("peers 12") && text.contains("lag 2 blocks"),
        "no live execution state: {text}"
    );
    ensure!(
        text.contains("[live] lighthouse")
            && text.contains("sync distance 4")
            && text.contains("peers 31"),
        "no live consensus state"
    );
    for leak in ["hunter2", "CANARY", "keystore", "/validators"] {
        ensure!(
            !text.to_lowercase().contains(&leak.to_lowercase()),
            "report leaks {leak}"
        );
    }
    let trace = vm.sudo("cat /tmp/trace.log")?.stdout;
    ensure!(
        !trace.trim().is_empty(),
        "the tracer recorded nothing, so the test proves nothing"
    );
    ensure!(
        trace.contains("/proc/mounts"),
        "the tracer did not see the expected reads"
    );
    for secret in [
        "keystore",
        "validators",
        "jwt",
        "password",
        "nodekey",
        "wallet",
        "secret",
    ] {
        ensure!(
            !trace.to_lowercase().contains(secret),
            "ht touched a secret path ({secret}): {trace}"
        );
    }
    log.pass("node check is read-only and never touches secrets");

    log.step("2 network gate: an unknown network is refused when testnet is declared");
    start_mocks("")?;
    let out = vm.sudo("printf 'MEASURE\\n' | ht run --profile ethereum-node --cpu-only")?;
    need_fail(&out, "unknown network")?;
    need_has(&out, "you declared testnet", "mismatch message")?;
    need(
        &vm.sudo(&format!("test ! -e {BASELINE}"))?,
        "no baseline before the gate",
    )?;
    log.pass("network gate");

    log.step("3 mainnet needs the typed phrase");
    let out = vm.sudo(
        "printf 'MEASURE\\nno\\n' | ht run --profile ethereum-node --cpu-only --network mainnet",
    )?;
    need_fail(&out, "mainnet without the phrase")?;
    need_has(&out, "WARNING: MAINNET", "strong warning")?;
    need_has(&out, "Mainnet was not confirmed", "refusal")?;
    need(
        &vm.sudo(&format!("test ! -e {BASELINE}"))?,
        "no baseline without mainnet consent",
    )?;
    log.pass("mainnet consent");

    log.step("4 testnet path: evidence is required, the VM has none");
    start_mocks("--sepolia")?;
    let out = vm.sudo("printf 'MEASURE\\n' | ht run --profile ethereum-node --cpu-only")?;
    need_has(
        &out,
        "Required evidence is missing: bare-metal",
        "governor gated",
    )?;
    need_has(
        &out,
        "Required evidence is missing: swap-pressure",
        "swappiness gated",
    )?;
    need_has(&out, "There are no suitable changes", "empty plan")?;
    ensure!(
        swappiness(vm)? == "60",
        "swappiness changed without evidence"
    );
    need(&vm.sudo("rm -rf /var/lib/hosttuner")?, "reset")?;
    log.pass("evidence gating on a node profile");

    log.step("5 node metrics before and after");
    let b1 =
        vm.sudo("printf 'MEASURE\\n' | ht bench --node-rpc-port 8545 --node-beacon-port 5052")?;
    need(&b1, "baseline node bench")?;
    need_has(&b1, "node RPC latency: 5 runs", "RPC series")?;
    need_has(&b1, "node sync lag: 5 runs", "sync lag series")?;
    let b2 = vm.sudo(
        "printf 'MEASURE\\n' | ht bench --after --node-rpc-port 8545 --node-beacon-port 5052",
    )?;
    need(&b2, "after node bench")?;
    need_has(
        &b2,
        "node RPC latency: before [5 runs",
        "before/after RPC row",
    )?;
    need_has(&b2, "Latency p95", "p95/p99 for RPC")?;
    let json = vm.sudo("ht report --format json")?;
    need(&json, "json export")?;
    let v: serde_json::Value = serde_json::from_str(&json.stdout)?;
    let verdicts = &v["verdicts"];
    for key in ["node RPC latency", "node RPC latency p99", "node sync lag"] {
        ensure!(
            verdicts.get(key).is_some(),
            "no verdict for {key}: {verdicts}"
        );
    }
    log.pass("node metrics");

    log.step("6 a closed API port is an error, never a success");
    need(
        &vm.sudo("pkill -f /opt/tw-mock/bin/geth; sleep 1; true")?,
        "stop geth",
    )?;
    let out = vm.sudo("printf 'MEASURE\\n' | ht bench --after --node-rpc-port 8545")?;
    ensure!(
        out.text().contains("RESULT NOT CONFIRMED") || out.text().contains("unconfirmed"),
        "a dead RPC was not reported as unconfirmed: {}",
        out.text()
    );
    need(&vm.sudo("pkill -f /opt/tw-mock/bin/; true")?, "cleanup")?;
    log.pass("closed port is unconfirmed");
    Ok(())
}

/// Starts the real TUI in the guest through `ssh -tt` with a pseudo-terminal.
fn start_tui(vm: &Vm) -> Result<crate::pty::Term> {
    start_tui_size(vm, 45, 170)
}

fn start_tui_size(vm: &Vm, rows: u16, cols: u16) -> Result<crate::pty::Term> {
    let mut cmd = vm.ssh_command();
    cmd.args([
        "-tt",
        "sudo env TERM=xterm-256color TW_NO_UPDATE_OFFER=1 ht",
    ]);
    crate::pty::Term::spawn(cmd, rows, cols)
}

fn until(
    what: &str,
    limit: Duration,
    term: &mut crate::pty::Term,
    cond: &dyn Fn() -> Result<bool>,
) -> Result<()> {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if cond()? {
            return Ok(());
        }
        term.settle(1.0);
    }
    bail!("did not happen: {what}")
}

/// After `!` some plans ask for a separate reboot consent: answer only if that screen shows.
fn reboot_prompt(term: &mut crate::pty::Term) -> Result<()> {
    term.settle(4.0);
    if term.has("manual") {
        term.send("R", 0.5)?;
    }
    Ok(())
}

/// The TUI end to end: refusal without a measurement, measure, apply, keep, then roll back.
fn tui_flow(vm: &Vm, log: &mut Log) -> Result<()> {
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    need(
        &vm.sudo("rm -rf /var/lib/hosttuner; sysctl -w vm.swappiness=60 >/dev/null")?,
        "start state",
    )?;
    let sw_is = |want: &'static str| move || -> Result<bool> { Ok(swappiness(vm)? == want) };
    let base_exists = || -> Result<bool> { Ok(vm.sudo(&format!("test -e {BASELINE}"))?.ok()) };
    log.step("1 the background check finishes and the task list appears");
    let mut t = start_tui(vm)?;
    t.wait("listening ports", Duration::from_secs(900))?;
    log.pass("start screen with the server card");

    log.step("2 apply without a baseline measurement is refused");
    for _ in 0..3 {
        t.send("\x1b[B", 0.4)?;
    }
    t.send("\r", 0.4)?;
    t.settle(8.0);
    ensure!(
        swappiness(vm)? == "60",
        "swappiness changed before any consent"
    );
    t.send("a", 0.4)?;
    t.wait("apply", Duration::from_secs(60))?;
    t.send("!", 0.4)?;
    reboot_prompt(&mut t)?;
    t.settle(5.0);
    ensure!(swappiness(vm)? == "60", "applied without a baseline");
    ensure!(!base_exists()?, "a baseline appeared without a measurement");
    log.pass("apply without a measurement was refused");

    log.step("3 measure, then apply and keep");
    t.send("m", 2.0)?;
    t.send("M", 0.4)?;
    until(
        "baseline saved",
        Duration::from_secs(420),
        &mut t,
        &base_exists,
    )?;
    t.settle(5.0);
    t.send("a", 0.4)?;
    t.wait("apply", Duration::from_secs(60))?;
    t.send("!", 0.4)?;
    reboot_prompt(&mut t)?;
    until(
        "swappiness became 10",
        Duration::from_secs(120),
        &mut t,
        &sw_is("10"),
    )?;
    t.settle(3.0);
    t.send("k", 2.0)?;
    ensure!(swappiness(vm)? == "10", "the kept change did not stay");
    t.send("q", 1.0)?;
    log.pass("measure, apply, keep");

    log.step("4 roll back from the command line");
    need(
        &vm.sudo("ht rollback latest >/dev/null")?,
        "rollback latest",
    )?;
    ensure!(swappiness(vm)? == "60", "swappiness did not return");
    need(
        &vm.sudo(&format!("test ! -e {SWAP_CONF}"))?,
        "settings file removed",
    )?;
    log.pass("rollback after the TUI");
    Ok(())
}

/// Guest with sysbench, fio, cyclictest, iperf3, wrk, a pgbench database and loopback services.
fn ensure_bench_guest(vm: &Vm, log: &mut Log) -> Result<()> {
    let virt = vm.sudo("systemd-detect-virt")?;
    ensure!(
        ["qemu", "kvm"].contains(&virt.stdout.trim()),
        "this test runs only in a disposable QEMU guest"
    );
    if vm.booted != "bench" {
        log.step("prepare the bench guest (packages, database, loopback services); saved as snapshot `bench`");
        vm.push(
            Path::new("crates/xtask/guest/bench-setup.sh"),
            "/tmp/bench-setup.sh",
            "0755",
        )?;
        need(
            &vm.sudo("TW_DISPOSABLE_GUEST=1 bash /tmp/bench-setup.sh")?,
            "bench setup",
        )?;
        vm.save_snapshot("bench")?;
        log.pass("bench guest prepared");
    }
    Ok(())
}

fn bench(vm: &Vm, log: &mut Log) -> Result<()> {
    ensure_bench_guest(vm, log)?;
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    let args = "--pgbench-db twbench --wrk-url http://127.0.0.1:18080/ --iperf-peer 127.0.0.1 --fio-scratch";
    need(
        &vm.sudo("rm -rf /var/lib/hosttuner; sysctl -w vm.swappiness=60 >/dev/null")?,
        "start state",
    )?;

    log.step("1 declined consent starts no load");
    let out = vm.sudo(&format!("echo NO | ht bench {args}"))?;
    need_fail(&out, "bench without MEASURE")?;
    need_has(&out, "No load was started", "no load")?;

    log.step("2 baseline, then apply, then the same tests again");
    need(
        &vm.sudo(&format!("echo MEASURE | ht bench {args}"))?,
        "baseline",
    )?;
    need_fail(
        &vm.sudo("ht report --format json")?,
        "a report without an after measurement",
    )?;
    ensure!(swappiness(vm)? == "60", "swappiness is not 60");
    let apply = vm.sudo("printf 'APPLY\\n' | ht apply low-latency")?;
    need(&apply, "apply")?;
    let id = id_after(&apply.stdout, "sudo ht rollback ")?;
    ensure!(swappiness(vm)? == "10", "the change was not applied");
    let after = vm.sudo(&format!("echo MEASURE | ht bench --after {args}"))?;
    need(&after, "after")?;
    let json = vm.sudo("ht report --format json")?;
    need(&json, "json export")?;
    let md = vm.sudo("ht report --format markdown")?;
    need(&md, "markdown export")?;
    need(&vm.sudo(&format!("ht rollback {id}"))?, "rollback")?;
    ensure!(swappiness(vm)? == "60", "swappiness did not return");
    need(
        &vm.sudo(&format!("test ! -e {SWAP_CONF}"))?,
        "settings file removed",
    )?;
    log.pass("rollback");

    log.step("3 the series are complete and the exports agree with the screen");
    let data: serde_json::Value = serde_json::from_str(&json.stdout)?;
    ensure!(
        data["before"]["baseline_id"] == data["after"]["baseline_id"],
        "before and after belong to different baselines"
    );
    ensure!(
        data["comparison"].as_str().map(str::trim) == Some(after.stdout.trim()),
        "the exported comparison differs from the printed one"
    );
    ensure!(
        md.stdout.starts_with("# HostTuner"),
        "markdown does not start with the title"
    );
    let want = [
        "sysbench CPU",
        "sysbench memory",
        "fio",
        "iperf3",
        "cyclictest",
        "pgbench",
        "wrk",
    ];
    for stage in ["before", "after"] {
        let m = &data[stage];
        ensure!(
            m["cpu_runs"].as_array().map(Vec::len) == Some(5),
            "{stage}: not five CPU runs"
        );
        let tools = m["tools"].as_array().context("no tools")?;
        let mut names: Vec<&str> = tools.iter().filter_map(|t| t["tool"].as_str()).collect();
        names.sort_unstable();
        let mut expected = want.to_vec();
        expected.sort_unstable();
        ensure!(names == expected, "{stage}: tools differ: {names:?}");
        for t in tools {
            let name = t["tool"].as_str().unwrap_or("?");
            let runs = t["runs"].as_array().context("no runs")?;
            ensure!(
                runs.len() == 5,
                "{stage} {name}: {} runs, errors: {}",
                runs.len(),
                t["errors"]
            );
            ensure!(
                t["errors"].as_array().is_none_or(|e| e.is_empty()),
                "{stage} {name}: errors {}",
                t["errors"]
            );
            let mut values: Vec<f64> = runs.iter().filter_map(|r| r["value"].as_f64()).collect();
            values.sort_by(|a, b| a.total_cmp(b));
            ensure!(
                t["stats"]["median"].as_f64() == values.get(2).copied(),
                "{stage} {name}: median is not the middle run"
            );
            if name != "iperf3" {
                for r in runs {
                    let (p95, p99) = (
                        r["p95_us"].as_f64().unwrap_or(-1.0),
                        r["p99_us"].as_f64().unwrap_or(-1.0),
                    );
                    ensure!(
                        0.0 <= p95 && p95 <= p99,
                        "{stage} {name}: p95/p99 out of order"
                    );
                }
            }
        }
    }
    ensure!(
        !data["comparison"]
            .as_str()
            .unwrap_or("")
            .contains("NOT CONFIRMED"),
        "the comparison contains NOT CONFIRMED"
    );
    log.pass("complete series and exports");
    Ok(())
}

/// Records `ht run` and the TUI for the screenshots in artifacts/show/.
fn show(vm: &Vm, log: &mut Log) -> Result<()> {
    ensure_bench_guest(vm, log)?;
    vm.push(Path::new("target/release/ht"), "/usr/local/bin/ht", "0755")?;
    let out_dir = PathBuf::from("artifacts/show");
    fs::create_dir_all(&out_dir)?;
    let name = vm.distro.name;
    need(
        &vm.sudo("sysctl -w vm.swappiness=60 >/dev/null; rm -rf /var/lib/hosttuner")?,
        "start state",
    )?;

    log.step("1 ht run with charts and analysis");
    let run = vm.sudo("printf 'MEASURE\\nAPPLY\\nMEASURE\\nKEEP\\n' | ht run --profile low-latency --iperf-peer 127.0.0.1")?;
    fs::write(out_dir.join(format!("{name}-run.txt")), run.text())?;
    need(&run, "ht run")?;
    let id = id_after(&run.stdout, "sudo ht rollback ")?;
    need(
        &vm.sudo(&format!(
            "ht rollback {id} >/dev/null; rm -rf /var/lib/hosttuner"
        ))?,
        "rollback",
    )?;
    ensure!(swappiness(vm)? == "60", "swappiness did not return");
    log.pass("run recorded");

    log.step("2 the TUI recorded with named checkpoints");
    let mut t = start_tui_size(vm, 48, 170)?;
    let have = |f: &str| -> Result<bool> {
        Ok(vm
            .sudo(&format!("test -e /var/lib/hosttuner/benchmarks/{f}"))?
            .ok())
    };
    let sw_is = |want: &'static str| move || -> Result<bool> { Ok(swappiness(vm)? == want) };
    t.wait("listening ports", Duration::from_secs(900))?;
    t.settle(2.0);
    t.mark("start");
    for _ in 0..3 {
        t.send("\x1b[B", 0.6)?;
    }
    t.mark("task-selected");
    t.send("\r", 5.0)?;
    t.mark("plan");
    t.send("m", 2.0)?;
    t.mark("measure-consent");
    t.send("M", 3.0)?;
    t.mark("measuring");
    until("baseline saved", Duration::from_secs(900), &mut t, &|| {
        have("baseline.json")
    })?;
    t.settle(6.0);
    t.mark("baseline-charts");
    t.send("a", 3.0)?;
    t.mark("confirm-apply");
    t.send("!", 3.0)?;
    reboot_prompt(&mut t)?;
    until(
        "swappiness 10",
        Duration::from_secs(120),
        &mut t,
        &sw_is("10"),
    )?;
    t.settle(4.0);
    t.mark("applied");
    t.send("m", 2.0)?;
    t.send("M", 3.0)?;
    t.mark("measuring-after");
    until("after saved", Duration::from_secs(900), &mut t, &|| {
        have("after.json")
    })?;
    t.settle(6.0);
    t.mark("after-charts");
    t.send("v", 2.0)?;
    t.mark("after-text-view");
    t.send("v", 2.0)?;
    t.send("r", 4.0)?;
    until(
        "rolled back",
        Duration::from_secs(120),
        &mut t,
        &sw_is("60"),
    )?;
    t.settle(3.0);
    t.mark("rolled-back");
    t.send("q", 1.0)?;
    fs::write(out_dir.join(format!("{name}-tui.raw")), &t.raw)?;
    let marks: Vec<_> = t
        .marks
        .iter()
        .map(|(n, o)| serde_json::json!({"name": n, "offset": o}))
        .collect();
    fs::write(
        out_dir.join(format!("{name}-tui.marks")),
        serde_json::to_string(&serde_json::json!({"rows": 48, "cols": 170, "marks": marks}))?,
    )?;
    need(
        &vm.sudo("rm -rf /var/lib/hosttuner; sysctl -w vm.swappiness=60 >/dev/null")?,
        "cleanup",
    )?;
    log.pass(&format!("recorded {} bytes", t.raw.len()));
    Ok(())
}

#[cfg(test)]
mod id_tests {
    use super::id_after;

    #[test]
    fn skips_the_placeholder_and_takes_the_last_id() {
        let text = "`sudo ht rollback ID`. old: sudo ht rollback 1-2. sudo ht rollback 17-3-0004.";
        assert_eq!(id_after(text, "sudo ht rollback ").unwrap(), "17-3-0004");
        assert!(id_after("sudo ht rollback ID", "sudo ht rollback ").is_err());
    }
}
