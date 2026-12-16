//! What runs on the server and what listens on it; a process can be asked to stop.
use anyhow::{Context, Result};
use serde::Serialize;
use std::{fs, process::Command};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Process {
    pub pid: u32,
    pub user: String,
    pub cpu: f32,
    pub memory: u64,
    pub name: String,
    /// Whether the program offers to stop it.
    pub stoppable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Port {
    pub protocol: String,
    pub address: String,
    pub port: u16,
    pub process: String,
    /// Reachable from other machines, as far as the address says.
    pub open: bool,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub processes: Vec<Process>,
    pub ports: Vec<Port>,
}

/// Without these the server or the way to it is lost.
const KEPT: [&str; 6] = [
    "systemd",
    "sshd",
    "sshd-session",
    "systemd-journal",
    "systemd-logind",
    "dbus-daemon",
];

/// Lines of `ps -eo pid=,ppid=,user=,pcpu=,rss=,comm=`.
fn parse_processes(text: &str, own: u32) -> Vec<Process> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid: u32 = fields.next()?.parse().ok()?;
            let parent: u32 = fields.next()?.parse().ok()?;
            let user = fields.next()?.to_owned();
            let cpu: f32 = fields.next()?.parse().ok()?;
            let memory: u64 = fields.next()?.parse::<u64>().ok()? * 1024;
            let name = fields.collect::<Vec<_>>().join(" ");
            // Kernel threads are children of process 2 and cannot be stopped.
            if pid == 2 || parent == 2 || name.is_empty() || pid == own {
                return None;
            }
            let stoppable = pid > 1 && !KEPT.contains(&name.as_str());
            Some(Process {
                pid,
                user,
                cpu,
                memory,
                name,
                stoppable,
            })
        })
        .collect()
}

/// Lines of `ss -tulnpH`.
fn parse_ports(text: &str) -> Vec<Port> {
    let mut ports: Vec<Port> = text
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let protocol = (*fields.first()?).to_owned();
            let (address, port) = fields.get(4)?.rsplit_once(':')?;
            let port = port.parse().ok()?;
            let process = fields
                .get(6..)
                .and_then(|rest| rest.join(" ").split('"').nth(1).map(str::to_owned))
                .unwrap_or_default();
            let bare = address.trim_matches(['[', ']']);
            let local = bare.starts_with("127.") || bare == "::1";
            Some(Port {
                protocol,
                address: address.to_owned(),
                port,
                process,
                open: !local,
            })
        })
        .collect();
    ports.sort_by(|a, b| (!a.open, a.port, &a.address).cmp(&(!b.open, b.port, &b.address)));
    ports.dedup_by(|a, b| a.port == b.port && a.protocol == b.protocol && a.address == b.address);
    ports
}

fn output(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .with_context(|| format!("{program} is not installed"))?;
    anyhow::ensure!(out.status.success(), "{program} reported an error");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The forty that use the most processor, then the most memory, and every listening port.
pub fn report() -> Result<Report> {
    let ps = output("ps", &["-eo", "pid=,ppid=,user=,pcpu=,rss=,comm="])?;
    let mut processes = parse_processes(&ps, std::process::id());
    processes.retain(|p| p.name != "ps");
    processes.sort_by(|a, b| {
        b.cpu
            .total_cmp(&a.cpu)
            .then_with(|| b.memory.cmp(&a.memory))
    });
    processes.truncate(40);
    let ports = output("ss", &["-tulnpH"]).map_or_else(|_| Vec::new(), |t| parse_ports(&t));
    Ok(Report { processes, ports })
}

/// Asks a process to end (SIGTERM). `name` must still be the name of `pid`, so that a number
/// taken over by another program is not hit.
pub fn stop(pid: u32, name: &str) -> Result<String> {
    let now = fs::read_to_string(format!("/proc/{pid}/comm"))
        .with_context(|| format!("there is no process {pid} any more"))?;
    anyhow::ensure!(
        now.trim_end() == name,
        "Process {pid} is now {}, not {name}; nothing was stopped",
        now.trim_end()
    );
    anyhow::ensure!(
        pid > 1 && !KEPT.contains(&name),
        "{name} is kept running: without it the server cannot be reached"
    );
    let id = i32::try_from(pid).context("no such process")?;
    // SAFETY: sending a signal has no memory effects.
    let sent = unsafe { libc::kill(id, libc::SIGTERM) };
    anyhow::ensure!(sent == 0, "Could not stop process {pid}");
    Ok(format!("Asked {name} ({pid}) to stop."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_and_ports_are_read() {
        let ps = "  1 0 root 0.0 100 systemd\n  2 0 root 0.0 0 kthreadd\n  9 2 root 0.0 0 kworker\n\
                  500 1 www-data 12.5 2048 nginx\n  600 1 root 0.0 10 sshd\n";
        let found = parse_processes(ps, 9999);
        let names: Vec<_> = found
            .iter()
            .map(|p| (p.name.as_str(), p.stoppable))
            .collect();
        assert_eq!(
            names,
            [("systemd", false), ("nginx", true), ("sshd", false)]
        );
        assert_eq!(found[1].memory, 2048 * 1024);

        let ss = "tcp LISTEN 0 511 127.0.0.1:6379 0.0.0.0:* users:((\"redis\",pid=1,fd=6))\n\
                  tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=2,fd=3))\n\
                  tcp LISTEN 0 128 [::]:22 [::]:*\n";
        let ports = parse_ports(ss);
        assert_eq!(ports.len(), 3);
        assert_eq!((ports[0].port, ports[0].open), (22, true));
        assert_eq!(ports[2].process, "redis");
        assert!(!ports[2].open);
    }
}
