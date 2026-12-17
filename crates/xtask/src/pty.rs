//! A pseudo-terminal for driving the real TUI through `ssh -tt`, and a record of everything it printed.
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io::{Read, Write},
    os::{fd::FromRawFd, unix::io::AsRawFd, unix::process::CommandExt},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// The printed text without escape sequences. The TUI does not repaint unchanged blank
/// cells but jumps over them, so a forward jump on the same row becomes spaces and any
/// other jump a new line. Without this `listening ports` is never one string.
#[derive(Default)]
struct Plain {
    text: Vec<u8>,
    row: usize,
    col: usize,
    /// Parameters of an escape sequence that is not complete yet.
    escape: Option<Vec<u8>>,
}

impl Plain {
    fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if let Some(seq) = &mut self.escape {
                if seq.is_empty() {
                    if b == b'[' {
                        seq.push(b);
                    } else {
                        self.escape = None;
                    }
                } else if (0x40..=0x7e).contains(&b) {
                    let params = String::from_utf8_lossy(&seq[1..]).into_owned();
                    self.escape = None;
                    if b == b'H' {
                        self.jump(&params);
                    }
                } else {
                    seq.push(b);
                }
            } else if b == 0x1b {
                self.escape = Some(Vec::new());
            } else {
                self.text.push(b);
                if b == b'\n' || b == b'\r' {
                    self.col = 0;
                } else if b & 0xc0 != 0x80 {
                    self.col += 1;
                }
            }
        }
    }

    fn jump(&mut self, params: &str) {
        let mut at = params
            .split(';')
            .map(|n| n.parse::<usize>().unwrap_or(1).max(1) - 1);
        let (row, col) = (at.next().unwrap_or(0), at.next().unwrap_or(0));
        if row != self.row || col < self.col {
            self.text.push(b'\n');
        } else {
            self.text.extend(std::iter::repeat_n(b' ', col - self.col));
        }
        (self.row, self.col) = (row, col);
    }
}

pub struct Term {
    master: File,
    child: Child,
    pub raw: Vec<u8>,
    plain: Plain,
    /// Matching starts here in the plain text; a successful `wait` moves it past the match.
    cursor: usize,
    pub marks: Vec<(String, usize)>,
}

impl Term {
    pub fn spawn(mut cmd: Command, rows: u16, cols: u16) -> Result<Term> {
        let (mut m, mut s) = (0, 0);
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe {
            libc::openpty(
                &mut m,
                &mut s,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                // macOS takes mutable pointers here, Linux const ones; a mutable one fits both.
                std::ptr::from_ref(&size).cast_mut(),
            )
        };
        ensure!(rc == 0, "openpty failed");
        let master = unsafe { File::from_raw_fd(m) };
        let slave = unsafe { File::from_raw_fd(s) };
        cmd.stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        drop(cmd); // closes the parent's copies of the slave side
        Ok(Term {
            master,
            child,
            raw: Vec::new(),
            plain: Plain::default(),
            cursor: 0,
            marks: Vec::new(),
        })
    }

    /// Reads what the program printed for up to `dur`.
    pub fn pump(&mut self, dur: Duration) {
        let end = Instant::now() + dur;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let mut fd = libc::pollfd {
                fd: self.master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut fd, 1, left.as_millis().min(500) as i32) };
            if ready > 0 {
                let mut buf = [0u8; 65536];
                match self.master.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        self.raw.extend_from_slice(&buf[..n]);
                        self.plain.feed(&buf[..n]);
                    }
                    _ => return, // the program ended
                }
            }
            if Instant::now() >= end {
                return;
            }
        }
    }

    pub fn settle(&mut self, secs: f64) {
        self.pump(Duration::from_secs_f64(secs));
    }

    pub fn send(&mut self, keys: &str, settle_secs: f64) -> Result<()> {
        self.master.write_all(keys.as_bytes())?;
        self.settle(settle_secs);
        Ok(())
    }

    fn find(&self, needle: &str) -> Option<usize> {
        let n = needle.as_bytes();
        self.plain.text[self.cursor..]
            .windows(n.len())
            .position(|w| w == n)
    }

    pub fn has(&self, needle: &str) -> bool {
        self.find(needle).is_some()
    }

    pub fn wait(&mut self, needle: &str, limit: Duration) -> Result<()> {
        let end = Instant::now() + limit;
        loop {
            if let Some(pos) = self.find(needle) {
                self.cursor += pos + needle.len();
                return Ok(());
            }
            ensure!(
                Instant::now() < end,
                "screen not found: {needle}. Last output: {}",
                String::from_utf8_lossy(
                    &self.plain.text[self.plain.text.len().saturating_sub(1500)..]
                )
            );
            self.pump(Duration::from_secs(1));
        }
    }

    pub fn mark(&mut self, name: &str) {
        self.settle(1.5);
        self.marks.push((name.to_owned(), self.raw.len()));
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::Plain;

    #[test]
    fn skipped_cells_become_spaces_even_across_reads() {
        let mut p = Plain::default();
        p.feed(b"\x1b[18;9H\x1b[39;49mlistening\x1b[18;");
        p.feed(b"19Hports\x1b[?25l\x1b[19;1Hnext");
        assert_eq!(
            String::from_utf8(p.text).unwrap(),
            "\nlistening ports\nnext"
        );
    }
}
