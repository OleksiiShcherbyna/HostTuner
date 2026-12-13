//! A pseudo-terminal for driving the real TUI through `ssh -tt`, and a record of everything it printed.
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io::{Read, Write},
    os::{fd::FromRawFd, unix::io::AsRawFd, unix::process::CommandExt},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub struct Term {
    master: File,
    child: Child,
    pub raw: Vec<u8>,
    /// Matching starts here; a successful `wait` moves it past the match.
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
                std::ptr::null(),
                &size,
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
                libc::ioctl(0, libc::TIOCSCTTY, 0);
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        drop(cmd); // closes the parent's copies of the slave side
        Ok(Term {
            master,
            child,
            raw: Vec::new(),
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
                    Ok(n) if n > 0 => self.raw.extend_from_slice(&buf[..n]),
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
        self.raw[self.cursor..]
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
                String::from_utf8_lossy(&self.raw[self.raw.len().saturating_sub(1500)..])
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
