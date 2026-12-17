//! PostgreSQL and MySQL/MariaDB at a glance: whether they run, the version, the size of each
//! database and how many connections are open of how many are allowed. Reading only, as root
//! through the local socket; nothing is changed and no password is needed or kept.
use serde::Serialize;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Database {
    pub name: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Server {
    /// `postgresql` or `mysql`.
    pub kind: String,
    pub installed: bool,
    pub running: bool,
    pub version: String,
    pub connections: Option<u64>,
    pub max_connections: Option<u64>,
    pub databases: Vec<Database>,
    /// Why nothing could be read, when it could not.
    pub note: String,
}

/// `name|bytes` or `name\tbytes` lines.
pub fn parse_sizes(text: &str) -> Vec<Database> {
    let mut out: Vec<Database> = text
        .lines()
        .filter_map(|l| {
            let (name, bytes) = l.rsplit_once(['|', '\t'])?;
            Some(Database {
                name: name.trim().to_owned(),
                bytes: bytes.trim().parse().ok()?,
            })
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
    out
}

/// `Threads_connected\t5` or `max_connections\t151`.
pub fn parse_pair(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(['\t', '|'])?;
        (k.trim() == key).then(|| v.trim().parse().ok())?
    })
}

fn out(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn have(program: &str) -> bool {
    out("sh", &["-c", &format!("command -v {program}")]).is_some()
}

fn active(units: &[&str]) -> bool {
    units
        .iter()
        .any(|u| out("systemctl", &["is-active", u]).is_some_and(|t| t.trim() == "active"))
}

fn postgres() -> Server {
    let mut s = Server {
        kind: "postgresql".into(),
        installed: have("psql"),
        ..Server::default()
    };
    if !s.installed {
        return s;
    }
    s.running = active(&["postgresql", "postgresql@*"])
        || out("sh", &["-c", "pgrep -x postgres >/dev/null && echo y"]).is_some();
    s.version = out("psql", &["--version"])
        .unwrap_or_default()
        .trim()
        .to_owned();
    if !s.running {
        return s;
    }
    let sql = |q: &str| {
        out(
            "runuser",
            &["-u", "postgres", "--", "psql", "-Atq", "-c", q],
        )
    };
    match sql("select datname, pg_database_size(datname) from pg_database where not datistemplate")
    {
        Some(t) => s.databases = parse_sizes(&t),
        None => {
            s.note = "Could not read as the postgres user.".into();
            return s;
        }
    }
    s.connections =
        sql("select count(*) from pg_stat_activity").and_then(|t| t.trim().parse().ok());
    s.max_connections = sql("show max_connections").and_then(|t| t.trim().parse().ok());
    s
}

fn mysql() -> Server {
    let client = ["mysql", "mariadb"].into_iter().find(|c| have(c));
    let mut s = Server {
        kind: "mysql".into(),
        installed: client.is_some(),
        ..Server::default()
    };
    let Some(client) = client else { return s };
    s.running = active(&["mysql", "mariadb", "mysqld"]);
    s.version = out(client, &["--version"])
        .unwrap_or_default()
        .trim()
        .to_owned();
    if !s.running {
        return s;
    }
    let sql = |q: &str| out(client, &["-N", "-B", "-e", q]);
    match sql(
        "select table_schema, sum(data_length+index_length) from information_schema.tables group by table_schema",
    ) {
        Some(t) => {
            s.databases = parse_sizes(&t)
                .into_iter()
                .filter(|d| {
                    !["information_schema", "performance_schema", "sys"].contains(&d.name.as_str())
                })
                .collect()
        }
        None => {
            s.note = "Could not read through the local socket as root.".into();
            return s;
        }
    }
    s.connections = sql("show status like 'Threads_connected'")
        .and_then(|t| parse_pair(&t, "Threads_connected"));
    s.max_connections = sql("show variables like 'max_connections'")
        .and_then(|t| parse_pair(&t, "max_connections"));
    s
}

pub fn status() -> Vec<Server> {
    vec![postgres(), mysql()]
        .into_iter()
        .filter(|s| s.installed)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_read_and_sorted() {
        let t = "app|1048576\npostgres|8000000\nbroken\nodd|name|12\n";
        let d = parse_sizes(t);
        assert_eq!(
            d[0],
            Database {
                name: "postgres".into(),
                bytes: 8_000_000
            }
        );
        assert_eq!(d[2].name, "odd|name");
        assert_eq!(d.len(), 3);
        let m = parse_sizes("shop\t2048\nmysql\t512\n");
        assert_eq!(m[0].name, "shop");
    }

    #[test]
    fn counters_are_read() {
        assert_eq!(
            parse_pair("Threads_connected\t5\n", "Threads_connected"),
            Some(5)
        );
        assert_eq!(
            parse_pair("max_connections\t151\n", "max_connections"),
            Some(151)
        );
        assert_eq!(parse_pair("x\t1\n", "y"), None);
    }
}
