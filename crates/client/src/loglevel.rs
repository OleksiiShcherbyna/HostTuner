//! Which lines of a log deserve a look.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Plain,
    /// Worth a look: a timeout, a dropped connection, a blocked packet.
    Warn,
    /// Something failed, or somebody is trying to get in.
    Bad,
}

/// Looked for at the start of a word, so that `failed` matches and `terror` does not.
const BAD: [&str; 22] = [
    "error",
    "err:",
    "fail",
    "fatal",
    "panic",
    "crit",
    "emerg",
    "segfault",
    "out of memory",
    "oom-kill",
    "oom killer",
    "killed process",
    "denied",
    "refused",
    "corrupt",
    "i/o error",
    "invalid user",
    "authentication fail",
    "break-in",
    "traceback",
    "exception",
    "unauthorized",
];

const WARN: [&str; 17] = [
    "warn",
    "timeout",
    "timed out",
    "reset by peer",
    "retry",
    "retrying",
    "deprecated",
    "unable",
    "cannot",
    "could not",
    "not found",
    "disconnect",
    "a password is required",
    "ufw block",
    "rejected",
    "too many",
    "no space left",
];

fn has(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(at, _)| {
        line[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphabetic())
    })
}

pub fn level(line: &str) -> Level {
    // "0 errors" and "errors=remount-ro" report that all is well.
    let line = line
        .to_lowercase()
        .replace("0 errors", "")
        .replace("no error", "")
        .replace("errors=remount", "");
    if has(&line, "no space left") || BAD.iter().any(|w| has(&line, w)) {
        Level::Bad
    } else if WARN.iter().any(|w| has(&line, w)) {
        Level::Warn
    } else {
        Level::Plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouble_is_told_from_ordinary_lines() {
        for bad in [
            "sshd[1]: error: kex_exchange_identification: read: Connection reset by peer",
            "Failed password for invalid user admin from 1.2.3.4",
            "kernel: Out of memory: Killed process 77 (mysqld)",
            "write failed: No space left on device",
            "nginx: [emerg] bind() failed (98: Address already in use)",
        ] {
            assert_eq!(level(bad), Level::Bad, "{bad}");
        }
        for warn in [
            "sudo: quix : a password is required ; COMMAND=/usr/bin/true",
            "[WARNING] config is deprecated",
            "upstream timed out while reading",
        ] {
            assert_eq!(level(warn), Level::Warn, "{warn}");
        }
        for plain in [
            "Started Daily apt download activities.",
            "EXT4-fs (vda1): re-mounted, opts: errors=remount-ro",
            "scan finished, 0 errors",
            "a terrorism news title",
        ] {
            assert_eq!(level(plain), Level::Plain, "{plain}");
        }
    }
}
