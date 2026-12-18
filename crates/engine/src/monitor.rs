//! A daily read-only check by a systemd timer, with an optional message to Telegram or e-mail.
use anyhow::{Context, Result};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const CONFIG: &str = "/etc/hosttuner/notify.toml";
const SERVICE: &str = "/etc/systemd/system/tunewright-check.service";
const TIMER: &str = "/etc/systemd/system/tunewright-check.timer";

#[derive(Debug, Default, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Notify {
    pub telegram_token: String,
    pub telegram_chat: String,
    pub email: String,
    /// A chat's incoming-webhook address (Slack, Discord, Mattermost ...): https only.
    pub webhook: String,
    /// An ntfy topic address, e.g. https://ntfy.sh/my-topic: https only.
    pub ntfy: String,
}

/// An address that may be put between quotes in a curl config: https, no quotes, no spaces.
pub fn valid_url(url: &str) -> bool {
    url.is_empty()
        || (url.len() <= 500
            && url.starts_with("https://")
            && url
                .chars()
                .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '`')))
}

fn config_quote(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

impl Notify {
    pub fn parse(text: &str) -> Result<Self> {
        // The parser's own message quotes the line, which may hold the token.
        let n: Self = toml::from_str(text).map_err(|e| {
            let line = e
                .span()
                .map_or(0, |s| text[..s.start].matches('\n').count() + 1);
            anyhow::anyhow!("could not parse notify.toml (line {line}); check names and quotes")
        })?;
        let safe = |s: &str, extra: &str| {
            s.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
        };
        anyhow::ensure!(
            safe(&n.telegram_token, ":_-") && safe(&n.telegram_chat, "-@_"),
            "Unexpected characters in the Telegram token or chat"
        );
        anyhow::ensure!(
            safe(&n.email, "@._+-") && !n.email.starts_with('-'),
            "Unexpected characters in the e-mail address"
        );
        anyhow::ensure!(
            valid_url(&n.webhook) && valid_url(&n.ntfy),
            "A webhook or ntfy address must start with https:// and hold no quotes or spaces"
        );
        Ok(n)
    }

    pub fn is_empty(&self) -> bool {
        (self.telegram_token.is_empty() || self.telegram_chat.is_empty())
            && self.email.is_empty()
            && self.webhook.is_empty()
            && self.ntfy.is_empty()
    }
}

pub struct Summary {
    pub attention: bool,
    pub text: String,
}

/// One short message: what needs a person's attention.
pub fn summarize(
    host: &str,
    security_updates: usize,
    updates: usize,
    problems: &[String],
    reboot: bool,
) -> Summary {
    let mut lines = vec![format!("HostTuner check of {host}")];
    for p in problems {
        lines.push(format!("PROBLEM: {p}"));
    }
    if security_updates > 0 {
        lines.push(format!(
            "Updates waiting: {updates}, {security_updates} of them for security."
        ));
    }
    if reboot {
        lines.push("A reboot is required to finish an update.".into());
    }
    let attention = lines.len() > 1;
    if !attention {
        lines.push("Nothing needs attention.".into());
    }
    Summary {
        attention,
        text: lines.join("\n"),
    }
}

pub fn check() -> Summary {
    let root = Path::new("/");
    let host = crate::scan_host();
    let facts = crate::audit::gather(root);
    let mut problems: Vec<String> = crate::audit::audit(&host, &facts)
        .into_iter()
        .filter(|i| i.severity == crate::audit::Severity::Problem)
        .map(|i| i.text)
        .collect();
    if let Ok(d) = crate::diagnose::run(root, 5, None) {
        problems.extend(
            d.findings
                .iter()
                .filter(|f| f.level == crate::diagnose::Level::Problem)
                .map(|f| f.text.clone()),
        );
    }
    let updates = crate::updates::available().unwrap_or_else(|e| {
        problems.push(format!("Could not check for updates: {e:#}"));
        Vec::new()
    });
    let name = fs::read_to_string("/etc/hostname").unwrap_or_default();
    summarize(
        name.trim(),
        updates.iter().filter(|p| p.security).count(),
        updates.len(),
        &problems,
        crate::updates::reboot_required(),
    )
}

/// Sends the message by every configured route. The token goes to curl on its standard input,
/// so that it never shows up in the process list.
pub fn send(notify: &Notify, text: &str) -> Result<Vec<&'static str>> {
    anyhow::ensure!(
        !notify.is_empty(),
        "No destination is set. Put telegram_token and telegram_chat, or email, into {CONFIG}"
    );
    // A program that exits early must not kill us with SIGPIPE and skip the other route.
    // SAFETY: changing the disposition of SIGPIPE has no memory effects.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    // Telegram refuses messages over 4096 characters.
    let text: String = text.chars().take(4000).collect();
    let feed = |mut command: Command, input: String| -> Result<()> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("{:?} is not installed", command.get_program()))?;
        child
            .stdin
            .take()
            .context("no input pipe")?
            .write_all(input.as_bytes())?;
        anyhow::ensure!(
            child.wait()?.success(),
            "{:?} reported an error",
            command.get_program()
        );
        Ok(())
    };
    let mut sent = Vec::new();
    let mut failed = Vec::new();
    if !notify.telegram_token.is_empty() && !notify.telegram_chat.is_empty() {
        let quoted = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        let mut curl = Command::new("curl");
        curl.args(["--fail", "--silent", "--max-time", "20", "-K", "-"]);
        let result = feed(
            curl,
            format!(
                "url = \"https://api.telegram.org/bot{}/sendMessage\"\ndata-urlencode = \"chat_id={}\"\ndata-urlencode = \"text={quoted}\"\n",
                notify.telegram_token, notify.telegram_chat
            ),
        );
        match result {
            Ok(()) => sent.push("Telegram"),
            Err(e) => failed.push(format!("Telegram: {e:#}")),
        }
    }
    if !notify.webhook.is_empty() {
        // Both keys: Slack and Mattermost read `text`, Discord reads `content`.
        let body = serde_json::json!({"text": text, "content": text}).to_string();
        let mut curl = Command::new("curl");
        curl.args(["--fail", "--silent", "--max-time", "20", "-K", "-"]);
        let result = feed(
            curl,
            format!(
                "url = \"{}\"\nheader = \"Content-Type: application/json\"\ndata = \"{}\"\n",
                notify.webhook,
                config_quote(&body)
            ),
        );
        match result {
            Ok(()) => sent.push("webhook"),
            Err(e) => failed.push(format!("webhook: {e:#}")),
        }
    }
    if !notify.ntfy.is_empty() {
        let mut curl = Command::new("curl");
        curl.args(["--fail", "--silent", "--max-time", "20", "-K", "-"]);
        let result = feed(
            curl,
            format!(
                "url = \"{}\"\nheader = \"Title: HostTuner\"\ndata = \"{}\"\n",
                notify.ntfy,
                config_quote(&text)
            ),
        );
        match result {
            Ok(()) => sent.push("ntfy"),
            Err(e) => failed.push(format!("ntfy: {e:#}")),
        }
    }
    if !notify.email.is_empty() {
        let mut mail = Command::new("sendmail");
        mail.args(["-i", "--", &notify.email]);
        let result = feed(
            mail,
            format!("To: {}\nSubject: HostTuner check\n\n{text}\n", notify.email),
        );
        match result {
            Ok(()) => sent.push("e-mail"),
            Err(e) => failed.push(format!("e-mail: {e:#}")),
        }
    }
    anyhow::ensure!(failed.is_empty(), "Not delivered. {}", failed.join("; "));
    Ok(sent)
}

/// Owned by root and not writable by anyone else, up to the top of the tree.
pub(crate) fn only_root_can_change(path: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    for p in path.ancestors() {
        let m = fs::metadata(p).with_context(|| format!("cannot check {}", p.display()))?;
        anyhow::ensure!(
            m.uid() == 0 && m.mode() & 0o022 == 0,
            "{} can be changed by someone other than root",
            p.display()
        );
    }
    Ok(())
}

pub fn load_notify() -> Result<Notify> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(CONFIG).with_context(|| format!("no {CONFIG}"))?;
    anyhow::ensure!(
        meta.uid() == 0 && meta.mode() & 0o077 == 0,
        "{CONFIG} holds a secret: run chown root {CONFIG} && chmod 600 {CONFIG}"
    );
    Notify::parse(&fs::read_to_string(CONFIG)?)
}

/// What a timer's service may not do. It only reads, so it gets no way to change the kernel,
/// the control groups or other users' temporary files.
pub const HARDEN_LIGHT: &str = "PrivateTmp=yes\nProtectKernelTunables=yes\nProtectKernelModules=yes\nProtectControlGroups=yes\nLockPersonality=yes\nRestrictRealtime=yes\n";

/// The same, and nothing new can be gained (no setuid), the disk is read-only but for the
/// folder of our own notes, and homes cannot be changed. Not for a service that sends mail
/// (the mail program is setgid and writes its spool) or runs apt (it writes its lists).
pub const HARDEN_STRICT: &str = "NoNewPrivileges=yes\nRestrictSUIDSGID=yes\nProtectSystem=strict\nReadWritePaths=-/var/lib/hosttuner\nProtectHome=read-only\n";

pub fn units(binary: &str) -> (String, String) {
    (
        format!(
            "[Unit]\nDescription=HostTuner daily check (read-only)\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=oneshot\nExecStart={binary} check --notify\nNice=10\n{HARDEN_LIGHT}"
        ),
        "[Unit]\nDescription=Run the HostTuner check every day\n\n[Timer]\nOnCalendar=daily\nRandomizedDelaySec=1h\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n".to_owned(),
    )
}

fn systemctl(args: &[&str]) -> Result<()> {
    let status = Command::new("systemctl").args(args).status()?;
    anyhow::ensure!(status.success(), "systemctl {} failed", args.join(" "));
    Ok(())
}

pub fn schedule(on: bool) -> Result<()> {
    crate::tui::ensure_root()?;
    if on {
        let binary = std::env::current_exe()?;
        // The timer runs this file as root: nobody else may be able to replace it.
        only_root_can_change(&binary)
            .context("install ht first: sudo install -m 0755 ht /usr/local/bin/ht")?;
        let binary = binary.to_str().context("unexpected program path")?;
        anyhow::ensure!(
            !binary.contains(char::is_whitespace),
            "Install ht to a path without spaces first"
        );
        let (service, timer) = units(binary);
        fs::write(SERVICE, service)?;
        fs::write(TIMER, timer)?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", "tunewright-check.timer"])
    } else {
        systemctl(&["disable", "--now", "tunewright-check.timer"])?;
        fs::remove_file(SERVICE)?;
        fs::remove_file(TIMER)?;
        systemctl(&["daemon-reload"])
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn webhook_and_ntfy_addresses_are_https_and_cannot_break_out_of_the_curl_config() {
        assert!(super::valid_url("") && super::valid_url("https://ntfy.sh/my-topic"));
        for bad in [
            "http://x.y/z",
            "https://x.y/\"; url = \"file:///etc/passwd",
            "https://x y",
            "https://x.y/a\nb",
            "https://x.y/a\\b",
        ] {
            assert!(!super::valid_url(bad), "{bad:?}");
        }
        assert_eq!(super::config_quote("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
        let n = super::Notify::parse("webhook = \"https://hooks.example/x\"\n").unwrap();
        assert!(!n.is_empty());
        assert!(super::Notify::parse("ntfy = \"http://plain\"\n").is_err());
    }

    use super::*;

    #[test]
    fn the_message_names_only_what_needs_attention() {
        let quiet = summarize("web1", 0, 3, &[], false);
        assert!(!quiet.attention && quiet.text.contains("Nothing needs attention"));
        let loud = summarize("web1", 2, 5, &["root login".into()], true);
        assert!(loud.attention);
        assert!(loud.text.contains("PROBLEM: root login"));
        assert!(loud.text.contains("5, 2 of them"));
        assert!(loud.text.contains("reboot"));
    }

    #[test]
    fn destinations_are_validated() {
        let ok = Notify::parse("telegram_token='1:ab_C'\ntelegram_chat='-100'\n").unwrap();
        assert!(!ok.is_empty());
        assert!(Notify::parse("").unwrap().is_empty());
        assert!(Notify::parse("email='-oQ/tmp@x'").is_err());
        assert!(Notify::parse("telegram_token='a\"b'").is_err());
        assert!(Notify::parse("password='x'").is_err());
        assert!(
            units("/usr/local/bin/ht")
                .0
                .contains("ExecStart=/usr/local/bin/ht check --notify")
        );
    }
}
