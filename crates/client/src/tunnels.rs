//! SSH tunnels: a port of this computer joined to a port beyond a server, or the other way
//! round, or a SOCKS proxy through the server. Each one is an `ssh -N` of its own, with the
//! login of the server it belongs to, started and stopped from the window.
use crate::ssh;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    process::{Child, Stdio},
    sync::{Mutex, MutexGuard},
};

/// What a tunnel does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// `-L`: this computer's port reaches `host:port` as the server sees it.
    #[default]
    Local,
    /// `-R`: the server's port reaches `host:port` as this computer sees it.
    Remote,
    /// `-D`: a SOCKS proxy on this computer's port; traffic leaves from the server.
    Dynamic,
}

/// A tunnel the person keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Saved {
    pub id: u64,
    pub server: u64,
    pub kind: Kind,
    /// The port that is opened: here for local and dynamic, on the server for remote.
    pub bind_port: u16,
    /// Where it leads (not used by a SOCKS proxy).
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
}

impl Saved {
    /// Why the tunnel cannot be made, in words for the person; `None` when it is fine.
    pub fn problem(&self) -> Option<&'static str> {
        if self.bind_port == 0 {
            return Some("The port to open must be 1–65535");
        }
        if self.kind != Kind::Dynamic {
            if self.port == 0 {
                return Some("The port it leads to must be 1–65535");
            }
            if !ssh::valid_host(&self.host) {
                return Some(
                    "The address it leads to is not valid (letters, digits, dots, dashes)",
                );
            }
        }
        None
    }

    /// The ssh option and its value. Local ports listen on this computer only.
    pub fn forward(&self) -> (&'static str, String) {
        match self.kind {
            Kind::Local => (
                "-L",
                format!("127.0.0.1:{}:{}:{}", self.bind_port, self.host, self.port),
            ),
            Kind::Remote => (
                "-R",
                format!("127.0.0.1:{}:{}:{}", self.bind_port, self.host, self.port),
            ),
            Kind::Dynamic => ("-D", format!("127.0.0.1:{}", self.bind_port)),
        }
    }

    pub fn describe(&self) -> String {
        match self.kind {
            Kind::Local => format!("localhost:{} → {}:{}", self.bind_port, self.host, self.port),
            Kind::Remote => format!("server:{} → {}:{}", self.bind_port, self.host, self.port),
            Kind::Dynamic => format!("SOCKS localhost:{}", self.bind_port),
        }
    }
}

fn running() -> MutexGuard<'static, HashMap<u64, Child>> {
    static MAP: std::sync::OnceLock<Mutex<HashMap<u64, Child>>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Starts the tunnel with the login of its server. The ssh process lives until `stop`.
pub fn start(saved: &Saved, target: &ssh::Target) -> Result<(), String> {
    if let Some(p) = saved.problem() {
        return Err(p.to_owned());
    }
    if is_running(saved.id) {
        return Ok(());
    }
    let mut command = ssh::tunnel(target, saved.forward())?;
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not run ssh: {e}"))?;
    running().insert(saved.id, child);
    Ok(())
}

/// True while the ssh process of the tunnel lives. A dead one (the login failed, the port was
/// taken, the connection dropped) is forgotten here, so the window shows it as stopped.
pub fn is_running(id: u64) -> bool {
    let mut map = running();
    match map.get_mut(&id) {
        Some(child) => match child.try_wait() {
            Ok(None) => true,
            _ => {
                map.remove(&id);
                false
            }
        },
        None => false,
    }
}

pub fn stop(id: u64) {
    if let Some(mut child) = running().remove(&id) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Every tunnel stops with the window.
pub fn stop_all() {
    let ids: Vec<u64> = running().keys().copied().collect();
    for id in ids {
        stop(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tunnel(kind: Kind) -> Saved {
        Saved {
            id: 1,
            server: 1,
            kind,
            bind_port: 8080,
            host: "db.internal".into(),
            port: 5432,
        }
    }

    #[test]
    fn each_kind_makes_its_ssh_option() {
        assert_eq!(
            tunnel(Kind::Local).forward(),
            ("-L", "127.0.0.1:8080:db.internal:5432".to_owned())
        );
        assert_eq!(
            tunnel(Kind::Remote).forward(),
            ("-R", "127.0.0.1:8080:db.internal:5432".to_owned())
        );
        assert_eq!(
            tunnel(Kind::Dynamic).forward(),
            ("-D", "127.0.0.1:8080".to_owned())
        );
    }

    #[test]
    fn bad_input_is_named() {
        let mut t = tunnel(Kind::Local);
        assert!(t.problem().is_none());
        t.bind_port = 0;
        assert!(t.problem().is_some());
        t.bind_port = 80;
        t.host = "-oProxyCommand=x".into();
        assert!(
            t.problem().is_some(),
            "an address that looks like an option"
        );
        t.host = "a b".into();
        assert!(t.problem().is_some());
        // A SOCKS proxy leads nowhere, so it needs no address.
        let mut d = tunnel(Kind::Dynamic);
        d.host.clear();
        d.port = 0;
        assert!(d.problem().is_none());
    }

    #[test]
    fn nothing_runs_until_started() {
        assert!(!is_running(424242));
        stop(424242);
    }
}
