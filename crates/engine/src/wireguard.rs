//! A WireGuard VPN server in a few steps: set it up (keys, the interface file, forwarding, the
//! firewall hole, start at boot), add a device and get its ready configuration, remove a device,
//! switch the whole thing off. Everything is one interface, `wg0`, in one file that carries our
//! mark; a file without the mark is somebody else's and is never touched.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    fs,
    io::Write,
    net::Ipv4Addr,
    path::Path,
    process::{Command, Stdio},
};

const DIR: &str = "/etc/wireguard";
const IFACE: &str = "wg0";
const MARK: &str = "# Written by HostTuner.";
const SYSCTL: &str = "/etc/sysctl.d/99-hosttuner-wireguard.conf";
pub const DEFAULT_PORT: u16 = 51820;
pub const DEFAULT_SUBNET: &str = "10.66.66.0/24";

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Peer {
    pub name: String,
    pub public_key: String,
    pub ip: String,
    /// Seconds since the device last talked to the server; `None` if never.
    pub handshake_ago: Option<u64>,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Status {
    pub installed: bool,
    /// Our file exists.
    pub configured: bool,
    pub running: bool,
    /// A `wg0.conf` that is not ours: nothing is done to it.
    pub foreign: bool,
    pub address: String,
    pub port: u16,
    pub endpoint: String,
    pub public_key: String,
    pub peers: Vec<Peer>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Client {
    pub name: String,
    pub ip: String,
    /// The text of the file for the device; it holds the device's private key and is shown once.
    pub config: String,
}

// ---------------------------------------------------------------- pure parts

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// An address or a host name a device can reach the server by.
pub fn valid_endpoint(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
}

/// `10.66.66.0/24` to the server's own address `10.66.66.1/24`, and the network it belongs to.
pub fn server_address(subnet: &str) -> Result<(Ipv4Addr, u8)> {
    let (ip, bits) = subnet
        .split_once('/')
        .context("write the network as 10.66.66.0/24")?;
    let ip: Ipv4Addr = ip.parse().context("that is not an IPv4 address")?;
    let bits: u8 = bits.parse().context("the prefix must be a number")?;
    ensure!(
        (16..=29).contains(&bits),
        "the prefix must be from /16 to /29"
    );
    let o = ip.octets();
    ensure!(
        o[0] == 10 || (o[0] == 172 && (16..32).contains(&o[1])) || (o[0] == 192 && o[1] == 168),
        "use a private network (10.x, 172.16–31.x or 192.168.x)"
    );
    let mask = u32::MAX << (32 - bits);
    Ok((Ipv4Addr::from((u32::from(ip) & mask) + 1), bits))
}

/// The first free address after the server's, skipping those in use.
pub fn next_ip(server: Ipv4Addr, bits: u8, used: &[Ipv4Addr]) -> Option<Ipv4Addr> {
    let mask = u32::MAX << (32 - bits);
    let network = u32::from(server) & mask;
    let last = network | !mask;
    ((network + 2)..last)
        .map(Ipv4Addr::from)
        .find(|ip| *ip != server && !used.contains(ip))
}

pub fn server_config(
    private: &str,
    address: Ipv4Addr,
    bits: u8,
    port: u16,
    endpoint: &str,
    nat_iface: Option<&str>,
) -> String {
    let mut text = format!(
        "{MARK}\n# endpoint: {endpoint}\n[Interface]\nAddress = {address}/{bits}\nListenPort = {port}\nPrivateKey = {private}\n"
    );
    // Devices that send all their traffic through the server need it to pass and to be
    // rewritten as its own; the rules come and go with the interface.
    if let Some(iface) = nat_iface {
        text += &format!(
            "PostUp = iptables -A FORWARD -i %i -j ACCEPT; iptables -A FORWARD -o %i -j ACCEPT; iptables -t nat -A POSTROUTING -o {iface} -j MASQUERADE\n\
             PostDown = iptables -D FORWARD -i %i -j ACCEPT; iptables -D FORWARD -o %i -j ACCEPT; iptables -t nat -D POSTROUTING -o {iface} -j MASQUERADE\n"
        );
    }
    text
}

pub fn peer_block(name: &str, public: &str, preshared: &str, ip: Ipv4Addr) -> String {
    format!(
        "\n[Peer]\n# name: {name}\nPublicKey = {public}\nPresharedKey = {preshared}\nAllowedIPs = {ip}/32\n"
    )
}

pub struct ClientSpec<'a> {
    pub private: &'a str,
    pub address: Ipv4Addr,
    pub server_public: &'a str,
    pub preshared: &'a str,
    pub endpoint: &'a str,
    pub port: u16,
    pub dns: Option<&'a str>,
    /// Send everything through the server, not only the VPN's own network.
    pub full_tunnel: bool,
    pub vpn_network: &'a str,
}

pub fn client_config(c: &ClientSpec) -> String {
    let host = if c.endpoint.contains(':') && !c.endpoint.starts_with('[') {
        format!("[{}]", c.endpoint)
    } else {
        c.endpoint.to_owned()
    };
    let mut text = format!(
        "[Interface]\nPrivateKey = {}\nAddress = {}/32\n",
        c.private, c.address
    );
    if let Some(dns) = c.dns {
        text += &format!("DNS = {dns}\n");
    }
    text += &format!(
        "\n[Peer]\nPublicKey = {}\nPresharedKey = {}\nEndpoint = {host}:{}\nAllowedIPs = {}\nPersistentKeepalive = 25\n",
        c.server_public,
        c.preshared,
        c.port,
        if c.full_tunnel {
            "0.0.0.0/0, ::/0"
        } else {
            c.vpn_network
        }
    );
    text
}

#[derive(Debug, Default, PartialEq)]
pub struct Conf {
    pub address: String,
    pub port: u16,
    pub endpoint: String,
    pub private_key: String,
    /// `(name, public key, ip)`.
    pub peers: Vec<(String, String, String)>,
}

pub fn parse_conf(text: &str) -> Conf {
    let mut c = Conf::default();
    let mut in_peer = false;
    let (mut name, mut key, mut ip) = (String::new(), String::new(), String::new());
    let flush = |c: &mut Conf, name: &mut String, key: &mut String, ip: &mut String| {
        if !key.is_empty() {
            c.peers.push((
                std::mem::take(name),
                std::mem::take(key),
                std::mem::take(ip),
            ));
        }
        name.clear();
        key.clear();
        ip.clear();
    };
    for line in text.lines().map(str::trim) {
        if line == "[Peer]" {
            flush(&mut c, &mut name, &mut key, &mut ip);
            in_peer = true;
        } else if line == "[Interface]" {
            flush(&mut c, &mut name, &mut key, &mut ip);
            in_peer = false;
        } else if let Some(v) = line.strip_prefix("# endpoint:") {
            c.endpoint = v.trim().to_owned();
        } else if let Some(v) = line.strip_prefix("# name:") {
            name = v.trim().to_owned();
        } else if let Some((k, v)) = line.split_once('=') {
            let (k, v) = (k.trim(), v.trim());
            match (in_peer, k) {
                (false, "Address") => c.address = v.to_owned(),
                (false, "ListenPort") => c.port = v.parse().unwrap_or(0),
                (false, "PrivateKey") => c.private_key = v.to_owned(),
                (true, "PublicKey") => key = v.to_owned(),
                (true, "AllowedIPs") => ip = v.split('/').next().unwrap_or_default().to_owned(),
                _ => {}
            }
        }
    }
    flush(&mut c, &mut name, &mut key, &mut ip);
    c
}

/// The file without the block of one device, or `None` if there is no such device.
pub fn without_peer(text: &str, name: &str) -> Option<String> {
    let blocks: Vec<&str> = text.split("\n[Peer]").collect();
    let wanted = format!("# name: {name}\n");
    let mut found = false;
    let mut out = String::from(blocks[0]);
    for block in &blocks[1..] {
        if !found && block.trim_start_matches('\n').starts_with(&wanted) {
            found = true;
            continue;
        }
        out += "\n[Peer]";
        out += block;
    }
    found.then_some(out)
}

/// The lines of `wg show wg0 dump` after the first: public key, preshared, endpoint, allowed IPs,
/// latest handshake (epoch seconds), received, sent, keepalive.
pub fn parse_dump(text: &str, now: u64) -> Vec<(String, Option<u64>, u64, u64)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 7 {
                return None;
            }
            let shaken: u64 = f[4].parse().ok()?;
            Some((
                f[0].to_owned(),
                (shaken > 0).then(|| now.saturating_sub(shaken)),
                f[5].parse().ok()?,
                f[6].parse().ok()?,
            ))
        })
        .collect()
}

// ---------------------------------------------------------------- the machine

fn conf_path() -> String {
    format!("{DIR}/{IFACE}.conf")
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

fn run(program: &str, args: &[&str]) -> Result<String> {
    let o = Command::new(program)
        .args(args)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .output()
        .with_context(|| format!("could not run {program}"))?;
    ensure!(
        o.status.success(),
        "{program} {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&o.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// A program that reads one text on its input and writes one on its output (`wg pubkey`).
fn filter(program: &str, args: &[&str], input: &str) -> Result<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("could not run {program}"))?;
    child
        .stdin
        .take()
        .context("no input pipe")?
        .write_all(input.as_bytes())?;
    let o = child.wait_with_output()?;
    ensure!(o.status.success(), "{program} {} failed", args.join(" "));
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

fn have_wg() -> bool {
    out("sh", &["-c", "command -v wg"]).is_some()
}

fn ours() -> Option<String> {
    fs::read_to_string(conf_path())
        .ok()
        .filter(|t| t.starts_with(MARK))
}

fn up() -> bool {
    out("ip", &["link", "show", IFACE]).is_some()
}

pub fn status() -> Status {
    let mut s = Status {
        installed: have_wg(),
        running: up(),
        ..Status::default()
    };
    let raw = fs::read_to_string(conf_path()).ok();
    s.foreign = raw.as_ref().is_some_and(|t| !t.starts_with(MARK));
    let Some(text) = raw.filter(|t| t.starts_with(MARK)) else {
        return s;
    };
    s.configured = true;
    let c = parse_conf(&text);
    s.address = c.address.clone();
    s.port = c.port;
    s.endpoint = c.endpoint.clone();
    if s.installed
        && let Ok(public) = filter("wg", &["pubkey"], &c.private_key)
    {
        s.public_key = public;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let live = if s.running && s.installed {
        out("wg", &["show", IFACE, "dump"])
            .map(|t| parse_dump(&t, now))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for (name, key, ip) in c.peers {
        let seen = live.iter().find(|l| l.0 == key);
        s.peers.push(Peer {
            name,
            ip,
            handshake_ago: seen.and_then(|l| l.1),
            rx: seen.map_or(0, |l| l.2),
            tx: seen.map_or(0, |l| l.3),
            public_key: key,
        });
    }
    s
}

fn default_iface() -> Option<String> {
    let t = out("ip", &["-4", "route", "show", "default"])?;
    let mut words = t.split_whitespace();
    while let Some(w) = words.next() {
        if w == "dev" {
            return words.next().map(str::to_owned);
        }
    }
    None
}

fn ufw_active() -> bool {
    out("ufw", &["status"]).is_some_and(|t| t.contains("Status: active"))
}

fn systemd() -> bool {
    Path::new("/run/systemd/system").exists()
}

fn write_private(path: &str, text: &str) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("cannot write {path}"))?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

/// Sets up the server: installs the tools, makes the keys and the interface, starts it.
pub fn setup(endpoint: &str, port: u16, subnet: &str) -> Result<String> {
    crate::tui::ensure_root()?;
    ensure!(
        valid_endpoint(endpoint),
        "the address devices connect to is not valid"
    );
    ensure!(port >= 1024, "use a port from 1024");
    let (address, bits) = server_address(subnet)?;
    ensure!(
        !Path::new(&conf_path()).exists() || ours().is_some(),
        "{} is not ours; it was not touched",
        conf_path()
    );
    ensure!(
        ours().is_none(),
        "the VPN is already set up; add a device, or switch it off first"
    );
    if !have_wg() {
        run(
            "apt-get",
            &[
                "install",
                "-y",
                "--no-install-recommends",
                "wireguard-tools",
            ],
        )?;
    }
    fs::create_dir_all(DIR)?;
    let private = run("wg", &["genkey"])?.trim().to_owned();
    let text = server_config(
        &private,
        address,
        bits,
        port,
        endpoint,
        default_iface().as_deref(),
    );
    write_private(&conf_path(), &text)?;
    fs::write(SYSCTL, "net.ipv4.ip_forward = 1\n")?;
    let _ = run("sysctl", &["-w", "net.ipv4.ip_forward=1"]);
    let mut note = String::new();
    if ufw_active() {
        run("ufw", &["allow", &format!("{port}/udp")])?;
        note += &format!("The firewall now lets UDP {port} in. ");
    }
    if systemd() {
        run(
            "systemctl",
            &["enable", "--now", &format!("wg-quick@{IFACE}")],
        )?;
    } else {
        run("wg-quick", &["up", IFACE])?;
        note += "There is no systemd here, so the VPN will not start by itself after a reboot. ";
    }
    Ok(format!(
        "The VPN is running on {endpoint}:{port}, network {subnet}. {note}Open UDP {port} at your provider's firewall too, if it has one."
    ))
}

fn state() -> Result<(String, Conf, Ipv4Addr, u8)> {
    let text = ours().context("the VPN is not set up by HostTuner")?;
    let c = parse_conf(&text);
    let (cidr_ip, bits) = c
        .address
        .split_once('/')
        .context("no address in the file")?;
    let server: Ipv4Addr = cidr_ip.parse().context("bad address in the file")?;
    let bits: u8 = bits.parse().unwrap_or(24);
    Ok((text, c, server, bits))
}

/// Adds a device and returns its ready configuration.
pub fn add_peer(name: &str, full_tunnel: bool, dns: Option<&str>) -> Result<Client> {
    crate::tui::ensure_root()?;
    ensure!(
        valid_name(name),
        "a name is letters, digits, - and _ (up to 32)"
    );
    let (text, conf, server, bits) = state()?;
    ensure!(
        !conf.peers.iter().any(|p| p.0 == name),
        "there is already a device with this name"
    );
    if let Some(d) = dns {
        ensure!(
            d.parse::<std::net::IpAddr>().is_ok(),
            "the DNS server must be an IP address"
        );
    }
    let used: Vec<Ipv4Addr> = conf.peers.iter().filter_map(|p| p.2.parse().ok()).collect();
    let ip = next_ip(server, bits, &used).context("the network has no free addresses")?;
    let private = run("wg", &["genkey"])?.trim().to_owned();
    let public = filter("wg", &["pubkey"], &private)?;
    let preshared = run("wg", &["genpsk"])?.trim().to_owned();
    let server_public = filter("wg", &["pubkey"], &conf.private_key)?;
    let mask = u32::MAX << (32 - u32::from(bits));
    let network = Ipv4Addr::from(u32::from(server) & mask);
    let vpn_network = format!("{network}/{bits}");
    let client = client_config(&ClientSpec {
        private: &private,
        address: ip,
        server_public: &server_public,
        preshared: &preshared,
        endpoint: &conf.endpoint,
        port: conf.port,
        dns,
        full_tunnel,
        vpn_network: &vpn_network,
    });
    write_private(
        &conf_path(),
        &(text + &peer_block(name, &public, &preshared, ip)),
    )?;
    if up() {
        // The new device works at once, without touching the others.
        let key_file = format!("{DIR}/.new-peer-{}", std::process::id());
        write_private(&key_file, &preshared)?;
        let live = run(
            "wg",
            &[
                "set",
                IFACE,
                "peer",
                &public,
                "preshared-key",
                &key_file,
                "allowed-ips",
                &format!("{ip}/32"),
            ],
        );
        let _ = fs::remove_file(&key_file);
        live?;
    }
    Ok(Client {
        name: name.to_owned(),
        ip: ip.to_string(),
        config: client,
    })
}

pub fn remove_peer(name: &str) -> Result<String> {
    crate::tui::ensure_root()?;
    let (text, conf, _, _) = state()?;
    let key = conf
        .peers
        .iter()
        .find(|p| p.0 == name)
        .map(|p| p.1.clone())
        .context("there is no device with this name")?;
    let Some(rest) = without_peer(&text, name) else {
        bail!("there is no device with this name");
    };
    write_private(&conf_path(), &rest)?;
    if up() {
        run("wg", &["set", IFACE, "peer", &key, "remove"])?;
    }
    Ok(format!("{name} can no longer connect."))
}

/// Stops the VPN and removes our file and our forwarding setting.
pub fn off() -> Result<String> {
    crate::tui::ensure_root()?;
    let (_, conf, _, _) = state()?;
    if systemd() {
        let _ = run(
            "systemctl",
            &["disable", "--now", &format!("wg-quick@{IFACE}")],
        );
    } else if up() {
        let _ = run("wg-quick", &["down", IFACE]);
    }
    if ufw_active() && conf.port > 0 {
        let _ = run("ufw", &["delete", "allow", &format!("{}/udp", conf.port)]);
    }
    fs::remove_file(conf_path())?;
    let _ = fs::remove_file(SYSCTL);
    Ok("The VPN is switched off and its settings are removed. The keys are gone with them.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_takes_the_first_address_and_devices_the_next() {
        let (server, bits) = server_address("10.66.66.0/24").unwrap();
        assert_eq!((server.to_string().as_str(), bits), ("10.66.66.1", 24));
        let used = ["10.66.66.2".parse().unwrap(), "10.66.66.4".parse().unwrap()];
        assert_eq!(
            next_ip(server, bits, &used).unwrap().to_string(),
            "10.66.66.3"
        );
        assert_eq!(
            next_ip(server, bits, &[]).unwrap().to_string(),
            "10.66.66.2"
        );
    }

    #[test]
    fn a_full_network_has_no_free_address() {
        let (server, bits) = server_address("10.0.0.0/29").unwrap();
        let used: Vec<Ipv4Addr> = (2..7).map(|n| Ipv4Addr::new(10, 0, 0, n)).collect();
        assert!(next_ip(server, bits, &used).is_none());
    }

    #[test]
    fn only_private_networks_with_a_sane_prefix() {
        assert!(server_address("8.8.8.0/24").is_err());
        assert!(server_address("10.0.0.0/8").is_err());
        assert!(server_address("10.0.0.0").is_err());
        assert!(server_address("192.168.5.0/24").is_ok());
        assert!(server_address("172.16.0.0/16").is_ok());
        assert!(server_address("172.32.0.0/24").is_err());
    }

    #[test]
    fn names_and_endpoints_cannot_smuggle_anything() {
        assert!(valid_name("my-phone_2"));
        assert!(!valid_name("a b"));
        assert!(!valid_name("x\n[Peer]"));
        assert!(!valid_name(""));
        assert!(valid_endpoint("vpn.example.com"));
        assert!(valid_endpoint("203.0.113.7"));
        assert!(!valid_endpoint("a b"));
        assert!(!valid_endpoint("-oProxyCommand=x"));
        assert!(!valid_endpoint("x\nPostUp = reboot"));
    }

    fn file() -> String {
        let (server, bits) = server_address("10.66.66.0/24").unwrap();
        let mut t = server_config("PRIV", server, bits, 51820, "vpn.example.com", Some("eth0"));
        t += &peer_block("phone", "PUBA", "PSKA", "10.66.66.2".parse().unwrap());
        t += &peer_block("laptop", "PUBB", "PSKB", "10.66.66.3".parse().unwrap());
        t
    }

    #[test]
    fn the_file_is_read_back() {
        let c = parse_conf(&file());
        assert_eq!(c.address, "10.66.66.1/24");
        assert_eq!(c.port, 51820);
        assert_eq!(c.endpoint, "vpn.example.com");
        assert_eq!(c.private_key, "PRIV");
        assert_eq!(
            c.peers,
            vec![
                ("phone".into(), "PUBA".into(), "10.66.66.2".into()),
                ("laptop".into(), "PUBB".into(), "10.66.66.3".into())
            ]
        );
    }

    #[test]
    fn one_device_leaves_and_the_other_stays() {
        let t = file();
        let rest = without_peer(&t, "phone").unwrap();
        let c = parse_conf(&rest);
        assert_eq!(c.peers.len(), 1);
        assert_eq!(c.peers[0].0, "laptop");
        assert!(rest.contains("PrivateKey = PRIV"));
        assert!(without_peer(&t, "nobody").is_none());
        // A name that is the start of another is not that other.
        assert!(without_peer(&t, "lap").is_none());
    }

    #[test]
    fn the_client_file_goes_through_the_server_only_when_asked() {
        let spec = |full| ClientSpec {
            private: "CPRIV",
            address: "10.66.66.2".parse().unwrap(),
            server_public: "SPUB",
            preshared: "PSK",
            endpoint: "vpn.example.com",
            port: 51820,
            dns: Some("1.1.1.1"),
            full_tunnel: full,
            vpn_network: "10.66.66.0/24",
        };
        let narrow = client_config(&spec(false));
        assert!(narrow.contains("AllowedIPs = 10.66.66.0/24"));
        assert!(narrow.contains("Endpoint = vpn.example.com:51820"));
        assert!(narrow.contains("DNS = 1.1.1.1"));
        assert!(client_config(&spec(true)).contains("AllowedIPs = 0.0.0.0/0, ::/0"));
        let v6 = client_config(&ClientSpec {
            endpoint: "2001:db8::1",
            ..spec(false)
        });
        assert!(v6.contains("Endpoint = [2001:db8::1]:51820"));
    }

    #[test]
    fn the_live_table_gives_ages_and_counters() {
        let dump = "PRIV\tPUB\t51820\toff\nPUBA\tPSK\t1.2.3.4:5\t10.66.66.2/32\t1000\t500\t900\t25\nPUBB\tPSK\t(none)\t10.66.66.3/32\t0\t0\t0\t25\n";
        let p = parse_dump(dump, 1060);
        assert_eq!(p[0], ("PUBA".into(), Some(60), 500, 900));
        assert_eq!(p[1].1, None);
    }
}
