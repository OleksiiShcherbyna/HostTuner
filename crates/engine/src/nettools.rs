//! Network tools for the Diagnosis tab: ping, dig, whois, traceroute, a port check, the
//! certificate of a site, the timing of an HTTP request, and iperf3. Each is read-only; it
//! sends a few packets to the host the person named. The target becomes one argument of a
//! program, never part of a shell line, and cannot look like an option.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    io::Write,
    net::{TcpStream, ToSocketAddrs},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const TOOLS: [&str; 8] = [
    "ping", "dig", "whois", "trace", "port", "tls", "http", "iperf3",
];
pub const RECORDS: [&str; 8] = ["A", "AAAA", "MX", "NS", "TXT", "CNAME", "SOA", "ANY"];

#[derive(Debug, Serialize, PartialEq)]
pub struct Outcome {
    pub tool: String,
    pub text: String,
    /// The apt package to install when the program is missing.
    pub missing: Option<String>,
}

/// A host name or an address: letters, digits, dots, dashes, colons (IPv6), no leading dash.
pub fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-:_".contains(c))
}

/// `http://` or `https://`, a host, an optional port and path; characters that are safe in an
/// argument and that a URL needs.
pub fn valid_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(h, p)| {
        if p.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            host
        }
    });
    url.len() <= 500
        && valid_host(host)
        && url
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c))
}

fn package_of(program: &str) -> &'static str {
    match program {
        "ping" => "iputils-ping",
        "dig" => "bind9-dnsutils",
        "whois" => "whois",
        "mtr" => "mtr-tiny",
        "traceroute" => "traceroute",
        "iperf3" => "iperf3",
        "curl" => "curl",
        _ => "openssl",
    }
}

fn has(program: &str) -> bool {
    ["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin"]
        .iter()
        .any(|d| std::path::Path::new(d).join(program).is_file())
}

fn run(program: &str, args: &[&str], input: Option<&str>) -> Result<String> {
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("{program} could not be started"))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        // The program may close the pipe early; that is not an error here.
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = child.wait_with_output()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}

fn port_check(host: &str, port: u16) -> Result<String> {
    let started = Instant::now();
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .with_context(|| format!("{host} does not resolve"))?
        .collect();
    let resolved = started.elapsed();
    ensure!(!addrs.is_empty(), "{host} has no address");
    let mut out = format!(
        "{host} resolves to {} in {} ms\n",
        addrs[0].ip(),
        resolved.as_millis()
    );
    for addr in addrs.iter().take(3) {
        let t = Instant::now();
        match TcpStream::connect_timeout(addr, Duration::from_secs(5)) {
            Ok(_) => out.push_str(&format!(
                "{addr}: port {port} is open, connected in {} ms\n",
                t.elapsed().as_millis()
            )),
            Err(e) => out.push_str(&format!("{addr}: port {port} is not reachable ({e})\n")),
        }
    }
    Ok(out)
}

fn tls_check(host: &str, port: u16) -> Result<String> {
    let target = format!("{host}:{port}");
    let hello = run(
        "openssl",
        &["s_client", "-connect", &target, "-servername", host],
        Some(""),
    )?;
    let Some(start) = hello.find("-----BEGIN CERTIFICATE-----") else {
        bail!(
            "No certificate came back from {target}:\n{}",
            hello.lines().take(6).collect::<Vec<_>>().join("\n")
        );
    };
    let end = hello[start..]
        .find("-----END CERTIFICATE-----")
        .map_or(hello.len(), |e| start + e + 25);
    let info = run(
        "openssl",
        &[
            "x509",
            "-noout",
            "-subject",
            "-issuer",
            "-dates",
            "-ext",
            "subjectAltName",
        ],
        Some(&hello[start..end]),
    )?;
    let mut text = format!("Certificate of {target}\n{info}");
    if let Some(line) = info.lines().find(|l| l.starts_with("notAfter="))
        && let Some(end) = crate::certs::parse_end_date(line)
    {
        {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            text.push_str(&format!(
                "Days left: {}\n",
                crate::certs::days_left(end, now)
            ));
        }
    }
    Ok(text)
}

/// One run of one tool. `seconds` is for iperf3 (1..=30); `reverse` makes the server send.
pub fn run_tool(
    tool: &str,
    target: &str,
    port: Option<u16>,
    record: &str,
    seconds: u32,
    reverse: bool,
) -> Result<Outcome> {
    ensure!(TOOLS.contains(&tool), "Unknown tool");
    let need = |program: &str| -> Option<Outcome> {
        (!has(program)).then(|| Outcome {
            tool: tool.to_owned(),
            text: format!("{program} is not installed on this server."),
            missing: Some(package_of(program).to_owned()),
        })
    };
    let done = |text: String| {
        Ok(Outcome {
            tool: tool.to_owned(),
            text,
            missing: None,
        })
    };
    if tool == "http" {
        ensure!(
            valid_url(target),
            "That does not look like an http or https address"
        );
        if let Some(o) = need("curl") {
            return Ok(o);
        }
        let text = run(
            "curl",
            &[
                "-sS",
                "-o",
                "/dev/null",
                "-m",
                "20",
                "--max-redirs",
                "5",
                "-L",
                "-w",
                "status %{http_code}\\nfinal address %{url_effective}\\nresolve %{time_namelookup} s\\nconnect %{time_connect} s\\ntls handshake %{time_appconnect} s\\nfirst byte %{time_starttransfer} s\\ntotal %{time_total} s\\nsize %{size_download} bytes\\nredirects %{num_redirects}\\n",
                "--",
                target,
            ],
            None,
        )?;
        return done(text);
    }
    ensure!(
        valid_host(target),
        "That does not look like a host name or an address"
    );
    match tool {
        "ping" => {
            if let Some(o) = need("ping") {
                return Ok(o);
            }
            done(run("ping", &["-c", "4", "-W", "2", "--", target], None)?)
        }
        "dig" => {
            if let Some(o) = need("dig") {
                return Ok(o);
            }
            ensure!(RECORDS.contains(&record), "Unknown record type");
            done(run("dig", &["+time=5", "+tries=1", target, record], None)?)
        }
        "whois" => {
            if let Some(o) = need("whois") {
                return Ok(o);
            }
            let text = run("whois", &["--", target], None)?;
            // The full answer is long; the top of it is what is wanted.
            done(text.lines().take(80).collect::<Vec<_>>().join("\n"))
        }
        "trace" => {
            if has("mtr") {
                done(run(
                    "mtr",
                    &["-r", "-w", "-n", "-c", "5", "--", target],
                    None,
                )?)
            } else if has("traceroute") {
                done(run(
                    "traceroute",
                    &["-n", "-m", "20", "-w", "2", "--", target],
                    None,
                )?)
            } else {
                Ok(Outcome {
                    tool: tool.into(),
                    text: "Neither mtr nor traceroute is installed on this server.".into(),
                    missing: Some("mtr-tiny".into()),
                })
            }
        }
        "port" => done(port_check(target, port.context("A port is needed")?)?),
        "tls" => {
            if let Some(o) = need("openssl") {
                return Ok(o);
            }
            done(tls_check(target, port.unwrap_or(443))?)
        }
        _ => {
            if let Some(o) = need("iperf3") {
                return Ok(o);
            }
            let seconds = seconds.clamp(1, 30).to_string();
            let port = port.unwrap_or(5201).to_string();
            let mut args = vec![
                "-c",
                target,
                "-p",
                &port,
                "-t",
                &seconds,
                "--connect-timeout",
                "5000",
            ];
            if reverse {
                args.push("-R");
            }
            done(run("iperf3", &args, None)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_can_never_look_like_an_option_or_a_shell_line() {
        for ok in ["example.com", "10.0.0.1", "2001:db8::1", "a-b.c_d"] {
            assert!(valid_host(ok), "{ok}");
        }
        for bad in [
            "", "-c", "--help", "a b", "a;b", "$(id)", "a|b", "a/b", "a\\nb",
        ] {
            assert!(!valid_host(bad), "{bad}");
        }
        assert!(valid_url("https://example.com/path?q=1"));
        assert!(valid_url("http://10.0.0.1:8080/"));
        for bad in [
            "ftp://x.com",
            "https://",
            "https://-x.com",
            "https://a b.com",
            "https://x.com/`id`",
            "file:///etc/passwd",
            "-o /etc/x",
        ] {
            assert!(!valid_url(bad), "{bad}");
        }
    }

    #[test]
    fn unknown_tools_and_records_are_refused() {
        assert!(run_tool("rm", "example.com", None, "A", 5, false).is_err());
        assert!(run_tool("ping", "-f", None, "A", 5, false).is_err());
        assert!(run_tool("http", "example.com", None, "A", 5, false).is_err());
        assert!(run_tool("port", "example.com", None, "A", 5, false).is_err());
    }
}
