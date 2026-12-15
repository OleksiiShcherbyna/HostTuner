//! When the certificates on this server run out. Read-only: it looks at the Let's Encrypt
//! certificates that certbot keeps and asks `openssl` for their end date.
use serde::Serialize;
use std::{
    path::Path,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cert {
    /// The name of the folder certbot made, usually the domain.
    pub name: String,
    pub days_left: i64,
}

/// Days from 1970-01-01 to a calendar date (the proleptic Gregorian calendar).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `notAfter=Mar 10 12:00:00 2027 GMT` → seconds since 1970.
pub fn parse_end_date(line: &str) -> Option<i64> {
    let text = line.trim().strip_prefix("notAfter=")?;
    let mut parts = text.split_whitespace();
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

pub fn days_left(end: i64, now: i64) -> i64 {
    (end - now).div_euclid(86_400)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The certificates under `root`/etc/letsencrypt/live, the soonest to end first.
pub fn scan(root: &Path) -> Vec<Cert> {
    let live = root.join("etc/letsencrypt/live");
    let Ok(dirs) = std::fs::read_dir(live) else {
        return Vec::new();
    };
    let mut out: Vec<Cert> = dirs
        .filter_map(Result::ok)
        .filter_map(|d| {
            let cert = d.path().join("cert.pem");
            cert.is_file().then_some((d.file_name(), cert))
        })
        .filter_map(|(name, cert)| {
            let o = Command::new("openssl")
                .args(["x509", "-enddate", "-noout", "-in"])
                .arg(&cert)
                .stdin(Stdio::null())
                .output()
                .ok()?;
            let end = parse_end_date(&String::from_utf8_lossy(&o.stdout))?;
            Some(Cert {
                name: name.to_string_lossy().into_owned(),
                days_left: days_left(end, now()),
            })
        })
        .collect();
    out.sort_by_key(|c| c.days_left);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_date_of_openssl_is_read_and_counted_in_days() {
        // 2027-03-10 12:00:00 UTC.
        let end = parse_end_date("notAfter=Mar 10 12:00:00 2027 GMT\n").unwrap();
        assert_eq!(end, 1_804_680_000);
        assert_eq!(days_left(end, end - 86_400 * 30 - 5), 30);
        assert_eq!(days_left(end, end + 10), -1);
        // A single-digit day is padded with a space by openssl.
        assert!(parse_end_date("notAfter=Jan  5 00:00:00 2026 GMT").is_some());
        assert_eq!(parse_end_date("garbage"), None);
        assert_eq!(parse_end_date("notAfter=Foo 10 12:00:00 2027 GMT"), None);
        // The epoch itself.
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn no_certbot_means_no_certificates() {
        let root = tempfile::tempdir().unwrap();
        assert!(scan(root.path()).is_empty());
    }
}
