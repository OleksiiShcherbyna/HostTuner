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
