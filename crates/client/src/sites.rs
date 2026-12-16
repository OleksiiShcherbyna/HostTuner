//! Websites the person wants watched from their own computer: whether they answer, how fast,
//! and how many days their certificate has left. It uses the `curl` and `openssl` that the
//! computer already has; nothing is sent anywhere but to the address the person typed.
use serde::Serialize;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outcome {
    pub status: Option<u16>,
    pub ms: Option<u64>,
    pub cert_days: Option<i64>,
    pub error: Option<String>,
}

impl Outcome {
    pub fn up(&self) -> bool {
        self.status.is_some_and(|s| (200..400).contains(&s))
    }
}

/// `http://` or `https://`, a host (letters, digits, dots, dashes), an optional port and path.
pub fn valid(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let (host_port, _) = rest.split_once(['/', '?', '#']).unwrap_or((rest, ""));
    let (host, port) = host_port.rsplit_once(':').unwrap_or((host_port, ""));
    url.len() <= 300
        && !host.is_empty()
        && !host.starts_with(['-', '.'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))
        && port.chars().all(|c| c.is_ascii_digit())
        && url
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~:/?#[]@&=%+".contains(c))
}

pub fn load(dir: &Path) -> Vec<String> {
    std::fs::read(dir.join("sites.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|u| valid(u))
        .collect()
}

pub fn save(dir: &Path, urls: &[String]) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join("sites.json"), serde_json::json!(urls).to_string());
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// `notAfter=Mar 10 12:00:00 2027 GMT` → seconds since 1970.
pub fn parse_end_date(line: &str) -> Option<i64> {
    let mut parts = line.trim().strip_prefix("notAfter=")?.split_whitespace();
    let name = parts.next()?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| *m == name)? as i64
        + 1;
    let day: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':').map(|x| x.parse::<i64>().ok());
    let (h, mi, s) = (clock.next()??, clock.next()??, clock.next()??);
    let year: i64 = parts.next()?.parse().ok()?;
    Some(days_from_civil(year, month, day) * 86_400 + h * 3600 + mi * 60 + s)
}

fn cert_days(url: &str) -> Option<i64> {
    let rest = url.strip_prefix("https://")?;
    let host_port = rest.split(['/', '?', '#']).next()?;
    let (host, port) = host_port.rsplit_once(':').unwrap_or((host_port, "443"));
    let mut hello = crate::quiet(&mut Command::new("openssl"))
        .args([
            "s_client",
            "-connect",
            &format!("{host}:{port}"),
            "-servername",
            host,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    drop(hello.stdin.take());
    let text = String::from_utf8_lossy(&hello.wait_with_output().ok()?.stdout).into_owned();
    let start = text.find("-----BEGIN CERTIFICATE-----")?;
    let end = text[start..].find("-----END CERTIFICATE-----")? + start + 25;
    let mut x509 = crate::quiet(&mut Command::new("openssl"))
        .args(["x509", "-noout", "-enddate"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    x509.stdin
        .take()?
        .write_all(&text.as_bytes()[start..end])
        .ok()?;
    let out = String::from_utf8_lossy(&x509.wait_with_output().ok()?.stdout).into_owned();
    let end = parse_end_date(&out)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    Some((end - now).div_euclid(86_400))
}

/// One look at one address; slow (up to 20 seconds), so not on the thread that draws.
pub fn check(url: &str) -> Outcome {
    if !valid(url) {
        return Outcome {
            status: None,
            ms: None,
            cert_days: None,
            error: Some("not an http(s) address".into()),
        };
    }
    let out = crate::quiet(&mut Command::new("curl"))
        .args([
            "-sS",
            "-o",
            "/dev/null",
            "-m",
            "15",
            "-L",
            "--max-redirs",
            "5",
            "-w",
            "%{http_code} %{time_total}",
            "--",
            url,
        ])
        .stdin(Stdio::null())
        .output();
    let (status, ms, error) = match out {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            let mut f = text.split_whitespace();
            let code: Option<u16> = f.next().and_then(|c| c.parse().ok()).filter(|c| *c > 0);
            let secs: Option<f64> = f.next().and_then(|t| t.parse().ok());
            let err = String::from_utf8_lossy(&o.stderr).trim().to_owned();
            (
                code,
                secs.map(|s| (s * 1000.0) as u64),
                (!err.is_empty() && code.is_none()).then_some(err),
            )
        }
        Err(e) => (None, None, Some(format!("curl could not start: {e}"))),
    };
    Outcome {
        status,
        ms,
        cert_days: cert_days(url),
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_addresses_are_watched() {
        for ok in [
            "https://example.com",
            "http://10.0.0.1:8080/a?b=1",
            "https://a-b.example.org/path",
        ] {
            assert!(valid(ok), "{ok}");
        }
        for bad in [
            "example.com",
            "ftp://x.com",
            "https://",
            "https://-x.com",
            "https://a b.com",
            "https://x.com/`id`",
            "https://x.com:80a/",
            "file:///etc/passwd",
            "https://x.com/;rm",
        ] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn the_end_date_is_counted_from_openssl_text() {
        assert_eq!(
            parse_end_date("notAfter=Mar 10 12:00:00 2027 GMT"),
            Some(1_804_680_000)
        );
        assert_eq!(parse_end_date("junk"), None);
        let up = |s| Outcome {
            status: Some(s),
            ms: None,
            cert_days: None,
            error: None,
        };
        assert!(up(200).up() && up(301).up() && !up(404).up() && !up(502).up());
    }

    /// Needs the network: `cargo test -p tw-client sites -- --ignored`.
    #[test]
    #[ignore]
    fn a_real_site_answers_with_a_certificate() {
        let o = check("https://example.com");
        assert!(o.up(), "{o:?}");
        assert!(o.cert_days.is_some_and(|d| d > 0), "{o:?}");
        assert!(!check("https://no-such-host.invalid").up());
    }

    #[test]
    fn a_list_survives_a_restart_and_drops_bad_entries() {
        let dir = std::env::temp_dir().join(format!("tw-sites-{}", crate::random_hex(4)));
        save(&dir, &["https://a.example".into(), "nonsense".into()]);
        assert_eq!(load(&dir), ["https://a.example"]);
        assert!(load(&dir.join("none")).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
