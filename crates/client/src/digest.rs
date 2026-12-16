//! Reads the text of an apt run and picks out what matters: how many packages were changed,
//! what went wrong and what needs attention. The window shows this above the full log.

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Digest {
    pub upgraded: usize,
    pub installed: usize,
    pub removed: usize,
    /// Packages apt set up or unpacked, when it did not print the summary line.
    pub configured: usize,
    pub errors: usize,
    pub warnings: usize,
    /// The lines worth reading, with how serious they are.
    pub key: Vec<(Kind, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Error,
    Warn,
    Good,
    Note,
}

/// How a single line of a log should be drawn.
pub fn classify(line: &str) -> Option<Kind> {
    let l = line.trim_start();
    let lower = l.to_ascii_lowercase();
    // The question asked before the run.
    if lower.contains("cannot be rolled back") {
        return None;
    }
    if l.starts_with("E:")
        || lower.starts_with("error")
        || lower.contains("failed")
        || lower.contains("cannot")
        || lower.contains("unable to")
        || lower.contains("dpkg: error")
    {
        Some(Kind::Error)
    } else if l.starts_with("W:")
        || lower.starts_with("warning")
        || lower.contains("held back")
        || lower.contains("restart")
        || lower.contains("reboot")
    {
        Some(Kind::Warn)
    } else if lower.contains(" upgraded,") || lower.starts_with("done") || lower.contains("success")
    {
        Some(Kind::Good)
    } else if l.starts_with("The following")
        || l.starts_with("Removing ")
        || l.starts_with("Purging ")
    {
        Some(Kind::Note)
    } else {
        None
    }
}

/// `3 upgraded, 1 newly installed, 0 to remove and 2 not upgraded.`
fn summary(line: &str) -> Option<(usize, usize, usize)> {
    if !line.contains(" upgraded,") || !line.contains("newly installed") {
        return None;
    }
    let number_before = |word: &str| -> usize {
        line.find(word)
            .and_then(|at| {
                line[..at]
                    .trim_end()
                    .rsplit(|c: char| !c.is_ascii_digit())
                    .next()
            })
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    Some((
        number_before(" upgraded,"),
        number_before(" newly installed"),
        number_before(" to remove"),
    ))
}

pub fn digest(text: &str) -> Digest {
    let mut d = Digest::default();
    let mut setups = 0;
    let mut removals = 0;
    for line in text.lines() {
        if let Some((up, new, gone)) = summary(line) {
            (d.upgraded, d.installed, d.removed) = (up, new, gone);
        }
        if line.starts_with("Setting up ") {
            setups += 1;
        }
        if line.starts_with("Removing ") || line.starts_with("Purging ") {
            removals += 1;
        }
        match classify(line) {
            Some(Kind::Error) => {
                d.errors += 1;
                d.key.push((Kind::Error, line.trim().to_owned()));
            }
            Some(Kind::Warn) => {
                d.warnings += 1;
                d.key.push((Kind::Warn, line.trim().to_owned()));
            }
            Some(Kind::Good) if summary(line).is_some() => {
                d.key.push((Kind::Good, line.trim().to_owned()));
            }
            _ => {}
        }
    }
    d.configured = setups;
    if d.removed == 0 {
        d.removed = removals;
    }
    d.key.dedup();
    d.key.truncate(12);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_line_gives_the_counts() {
        let d = digest(
            "Reading package lists...\n3 upgraded, 1 newly installed, 2 to remove and 4 not upgraded.\nSetting up a (1)\nSetting up b (2)\n",
        );
        assert_eq!(
            (d.upgraded, d.installed, d.removed, d.configured),
            (3, 1, 2, 2)
        );
        assert_eq!(d.key.len(), 1);
        assert_eq!(d.key[0].0, Kind::Good);
    }

    #[test]
    fn errors_and_warnings_are_picked_out() {
        let d = digest("E: Unable to locate package x\nW: something odd\nSetting up y\n");
        assert_eq!((d.errors, d.warnings), (1, 1));
        assert_eq!(
            d.key[0],
            (Kind::Error, "E: Unable to locate package x".into())
        );
    }

    #[test]
    fn removals_are_counted_without_a_summary() {
        let d = digest("Removing foo (1)\nPurging bar (2)\n");
        assert_eq!(d.removed, 2);
        assert_eq!(classify("Removing foo (1)"), Some(Kind::Note));
        assert_eq!(classify("Unpacking foo"), None);
    }
}
