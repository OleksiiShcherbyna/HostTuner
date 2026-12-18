//! `~/.ssh/config` read for the servers in it, so they need not be typed again. Only plain
//! entries are taken: names with wildcards, `Match` blocks and includes are left out.

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entry {
    /// The name after `Host`.
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    pub key_path: String,
    /// The entry goes through another server; the window cannot do that yet.
    pub jump: bool,
}

/// One PuTTY saved session (`~/.putty/sessions/NAME`, lines `Key=value`). Only SSH sessions with
/// a host are taken. The file name is the session name, with `%20` and the like for odd signs.
pub fn parse_putty(file_name: &str, text: &str) -> Option<Entry> {
    let mut e = Entry {
        name: unescape(file_name),
        ..Entry::default()
    };
    let mut ssh = true;
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key {
            "HostName" => e.host = value.to_owned(),
            "UserName" => e.user = value.to_owned(),
            "PortNumber" => e.port = value.parse().ok().filter(|p| *p != 0),
            "PublicKeyFile" => e.key_path = value.to_owned(),
            "Protocol" => ssh = value == "ssh",
            "ProxyHost" if !value.is_empty() => e.jump = true,
            _ => {}
        }
    }
    // `user@host` is allowed in the host field.
    if let Some((user, host)) = e.host.clone().split_once('@') {
        if e.user.is_empty() {
            e.user = user.to_owned();
        }
        e.host = host.to_owned();
    }
    (ssh && !e.host.is_empty() && e.name != "Default Settings").then_some(e)
}

/// `%20` and friends back to the signs they stand for.
fn unescape(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len() + 0
            && let Ok(v) = u8::from_str_radix(&name[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse(text: &str, home: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    // Lines before the first `Host` and inside `Host *` apply to everyone: kept as defaults.
    let mut defaults = Entry::default();
    let mut current: Option<Entry> = None;
    let mut is_default_block = true;
    let mut skip = false;
    let flush = |current: &mut Option<Entry>, out: &mut Vec<Entry>| {
        if let Some(e) = current.take()
            && !e.host.is_empty()
        {
            out.push(e);
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (
                k.to_ascii_lowercase(),
                v.trim().trim_start_matches('=').trim(),
            ),
            None => continue,
        };
        let value = value.trim_matches('"');
        match key.as_str() {
            "host" => {
                flush(&mut current, &mut out);
                let names: Vec<&str> = value.split_whitespace().collect();
                is_default_block = names == ["*"];
                skip = names.iter().any(|n| n.contains(['*', '?', '!']));
                if !is_default_block && !skip {
                    current = Some(Entry {
                        name: names[0].to_owned(),
                        host: names[0].to_owned(),
                        user: defaults.user.clone(),
                        port: defaults.port,
                        key_path: defaults.key_path.clone(),
                        jump: false,
                    });
                }
            }
            "match" => {
                flush(&mut current, &mut out);
                skip = true;
                is_default_block = false;
            }
            _ => {
                let target = if is_default_block && current.is_none() {
                    Some(&mut defaults)
                } else if skip {
                    None
                } else {
                    current.as_mut()
                };
                let Some(e) = target else { continue };
                match key.as_str() {
                    "hostname" => e.host = value.to_owned(),
                    "user" => e.user = value.to_owned(),
                    "port" => e.port = value.parse().ok().filter(|p| *p > 0),
                    "identityfile" => {
                        e.key_path = match value.strip_prefix("~/") {
                            Some(rest) => format!("{home}/{rest}"),
                            None => value.to_owned(),
                        }
                    }
                    "proxyjump" | "proxycommand" => e.jump = true,
                    _ => {}
                }
            }
        }
    }
    flush(&mut current, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_putty_session_gives_host_user_port_and_key() {
        let text = "Protocol=ssh\nHostName=deploy@10.1.2.3\nPortNumber=2200\nPublicKeyFile=C:\\k\\id.ppk\n";
        let e = parse_putty("web%20one", text).unwrap();
        assert_eq!(
            (e.name.as_str(), e.host.as_str(), e.user.as_str(), e.port),
            ("web one", "10.1.2.3", "deploy", Some(2200))
        );
        assert!(parse_putty("telnet", "Protocol=telnet\nHostName=h\n").is_none());
        assert!(parse_putty("Default%20Settings", "HostName=h\n").is_none());
    }

    #[test]
    fn plain_entries_are_read_and_the_rest_is_left() {
        let text = "Host *\n  User deploy\n  Port 2222\n\nHost web1\n  HostName 10.0.0.5\n  IdentityFile ~/.ssh/web\n\nHost db\n  HostName db.example.com\n  User root\n  Port 22\n  ProxyJump web1\n\nHost *.internal\n  User x\n\nMatch host foo\n  User y\n\nHost last\n";
        let e = parse(text, "/home/me");
        assert_eq!(e.len(), 3);
        assert_eq!(
            e[0],
            Entry {
                name: "web1".into(),
                host: "10.0.0.5".into(),
                user: "deploy".into(),
                port: Some(2222),
                key_path: "/home/me/.ssh/web".into(),
                jump: false
            }
        );
        assert!(e[1].jump && e[1].user == "root" && e[1].port == Some(22));
        assert_eq!(e[2].host, "last");
    }
}
