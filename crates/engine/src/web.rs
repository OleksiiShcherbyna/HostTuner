//! Websites served by this server: the sites Nginx and Caddy know, their certificates, renewing
//! one, and adding a site with its certificate.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

const AVAILABLE: &str = "/etc/nginx/sites-available";
const ENABLED: &str = "/etc/nginx/sites-enabled";
/// The first line of the files written here; only those are removed here.
const MARK: &str = "# Written by HostTuner.";
/// Sites written before the rename are still ours.
const OLD_MARK: &str = "# Written by Tunewright.";

fn ours(text: &str) -> bool {
    text.starts_with(MARK) || text.starts_with(OLD_MARK)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Site {
    pub server: &'static str,
    pub domains: Vec<String>,
    /// Where requests go: an address behind it, or a folder.
    pub target: String,
    pub https: bool,
    /// Made by HostTuner, so it can be removed here.
    pub own: bool,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub nginx: bool,
    pub caddy: bool,
    pub certbot: bool,
    /// Whether certbot renews by itself.
    pub auto_renew: bool,
    pub sites: Vec<Site>,
    pub certs: Vec<crate::certs::Cert>,
}

/// Words, `{`, `}` and `;` of an Nginx configuration, comments left out.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let spaced = line
            .replace('{', " { ")
            .replace('}', " } ")
            .replace(';', " ; ");
        out.extend(spaced.split_whitespace().map(str::to_owned));
    }
    out
}

fn nginx_sites(text: &str) -> Vec<Site> {
    let mut sites = Vec::new();
    let mut words: Vec<String> = Vec::new();
    // Depth of braces, and the depth at which the server block being read began.
    let mut depth = 0;
    let mut open: Option<(usize, Site)> = None;
    for token in tokens(text) {
        match token.as_str() {
            "{" => {
                depth += 1;
                if words.first().is_some_and(|w| w == "server") && words.len() == 1 {
                    let site = Site {
                        server: "nginx",
                        domains: Vec::new(),
                        target: String::new(),
                        https: false,
                        own: ours(text),
                    };
                    open = Some((depth, site));
                }
                words.clear();
            }
            "}" => {
                if open.as_ref().is_some_and(|(at, _)| *at == depth)
                    && let Some((_, site)) = open.take()
                {
                    sites.push(site);
                }
                depth = depth.saturating_sub(1);
                words.clear();
            }
            ";" => {
                if let Some((_, site)) = &mut open
                    && let Some((name, rest)) = words.split_first()
                {
                    match name.as_str() {
                        "server_name" => site
                            .domains
                            .extend(rest.iter().filter(|d| *d != "_").cloned()),
                        "listen" => {
                            site.https |= rest.iter().any(|w| w == "ssl" || w.ends_with("443"));
                        }
                        "proxy_pass" => site.target = rest.join(" "),
                        "root" if site.target.is_empty() => site.target = rest.join(" "),
                        _ => {}
                    }
                }
                words.clear();
            }
            _ => words.push(token),
        }
    }
    sites
}

/// The addresses at the outer level of a Caddyfile.
fn caddy_sites(text: &str) -> Vec<Site> {
    let mut sites: Vec<Site> = Vec::new();
    let mut depth = 0i32;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if depth == 0 && line.ends_with('{') {
            let head = line.trim_end_matches('{').trim();
            // An empty head holds general options; a name in brackets is a snippet.
            if !head.is_empty() && !head.starts_with('(') {
                let domains: Vec<String> = head
                    .split([',', ' '])
                    .filter(|d| !d.is_empty())
                    .map(str::to_owned)
                    .collect();
                let https = !domains
                    .iter()
                    .all(|d| d.starts_with("http://") || d.starts_with(':'));
                sites.push(Site {
                    server: "caddy",
                    domains,
                    target: String::new(),
                    https,
                    own: false,
                });
            }
        } else if let Some(site) = sites.last_mut()
            && depth > 0
        {
            let mut words = line.split_whitespace();
            if matches!(words.next(), Some("reverse_proxy" | "root")) && site.target.is_empty() {
                site.target = words
                    .filter(|w| !matches!(*w, "*" | "{"))
                    .collect::<Vec<_>>()
                    .join(" ");
            }
        }
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
    }
    sites
}

fn has(program: &str) -> bool {
    ["/usr/sbin", "/usr/bin", "/usr/local/bin", "/snap/bin"]
        .iter()
        .any(|d| Path::new(d).join(program).is_file())
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("{program} is not installed"))?;
    let said = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    ensure!(
        out.status.success(),
        "{program} failed: {}",
        said(&[out.stderr.as_slice(), b"\n", out.stdout.as_slice()].concat())
    );
    Ok(said(&out.stdout))
}

pub fn report() -> Report {
    let mut sites = Vec::new();
    for folder in [ENABLED, "/etc/nginx/conf.d"] {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if let Ok(text) = fs::read_to_string(entry.path()) {
                sites.extend(nginx_sites(&text));
            }
        }
    }
    sites.retain(|s| !s.domains.is_empty());
    if let Ok(text) = fs::read_to_string("/etc/caddy/Caddyfile") {
        sites.extend(caddy_sites(&text));
    }
    sites.sort_by(|a, b| a.domains.cmp(&b.domains));
    let active = |unit: &str| run("systemctl", &["is-active", "-q", unit]).is_ok();
    Report {
        nginx: has("nginx"),
        caddy: has("caddy"),
        certbot: has("certbot"),
        auto_renew: active("certbot.timer") || active("snap.certbot.renew.timer"),
        sites,
        certs: crate::certs::scan(Path::new("/")),
    }
}

fn valid_domain(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && !name.starts_with(['.', '-'])
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Renews one certificate. Without `force` certbot only does it in the last thirty days;
/// forcing counts against the weekly limit of Let's Encrypt.
pub fn renew(name: &str, force: bool) -> Result<String> {
    ensure!(valid_domain(name), "`{name}` is not a certificate name");
    ensure!(has("certbot"), "certbot is not installed");
    let mut args = vec!["renew", "--non-interactive", "--cert-name", name];
    if force {
        args.push("--force-renewal");
    }
    let said = run("certbot", &args)?;
    if has("nginx") && run("nginx", &["-t"]).is_ok() {
        run("systemctl", &["reload", "nginx"])?;
    }
    if said.contains("not yet due") {
        return Ok(format!(
            "{name} is not due yet: certbot renews in the last thirty days."
        ));
    }
    Ok(format!("{name} was renewed."))
}

/// The configuration of one site: `to` is an address behind it (`http://…`) or a folder.
fn config(domain: &str, to: &str) -> Result<String> {
    let plain = |s: &str| {
        !s.contains("..")
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "/._-:".contains(c))
    };
    let what = if (to.starts_with("http://") || to.starts_with("https://")) && plain(to) {
        format!(
            "    location / {{\n        proxy_pass {to};\n        proxy_http_version 1.1;\n        \
             proxy_set_header Host $host;\n        proxy_set_header X-Real-IP $remote_addr;\n        \
             proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        \
             proxy_set_header X-Forwarded-Proto $scheme;\n        \
             proxy_set_header Upgrade $http_upgrade;\n        \
             proxy_set_header Connection $http_connection;\n    }}\n"
        )
    } else if to.starts_with('/') && to.len() > 1 && plain(to) {
        format!("    root {to};\n    index index.html;\n")
    } else {
        bail!("Say where the site leads: http://127.0.0.1:3000 or a folder like /var/www/site");
    };
    Ok(format!(
        "{MARK}\nserver {{\n    listen 80;\n    listen [::]:80;\n    server_name {domain};\n{what}}}\n"
    ))
}

/// Adds a site to Nginx and, when `email` is given, gets it a certificate from Let's Encrypt
/// (which accepts its terms of service in the person's name).
pub fn add(domain: &str, to: &str, email: &str) -> Result<String> {
    ensure!(valid_domain(domain), "`{domain}` is not a domain name");
    ensure!(
        has("nginx") && Path::new(AVAILABLE).is_dir(),
        "Nginx is not installed (apt install nginx)"
    );
    if !email.is_empty() {
        ensure!(
            email.contains('@') && !email.starts_with('-') && !email.contains(char::is_whitespace),
            "`{email}` is not an e-mail address"
        );
        ensure!(
            has("certbot"),
            "certbot is not installed (apt install certbot python3-certbot-nginx)"
        );
    }
    ensure!(
        !report()
            .sites
            .iter()
            .any(|s| s.domains.iter().any(|d| d == domain)),
        "{domain} is already served"
    );
    let text = config(domain, to)?;
    let file = Path::new(AVAILABLE).join(domain);
    let link = Path::new(ENABLED).join(domain);
    ensure!(
        !file.exists() && !link.exists(),
        "{} is already there",
        file.display()
    );
    if to.starts_with('/') {
        fs::create_dir_all(to)?;
    }
    fs::write(&file, text)?;
    std::os::unix::fs::symlink(&file, &link)?;
    let undo = || {
        let _ = fs::remove_file(&link);
        let _ = fs::remove_file(&file);
    };
    if let Err(e) = run("nginx", &["-t"]).and_then(|_| run("systemctl", &["reload", "nginx"])) {
        undo();
        return Err(e.context("Nginx did not accept the site; nothing was left behind"));
    }
    if email.is_empty() {
        return Ok(format!("http://{domain} is set up."));
    }
    let args = [
        "--nginx",
        "--non-interactive",
        "--agree-tos",
        "--redirect",
        "-m",
        email,
        "-d",
        domain,
    ];
    match run("certbot", &args) {
        Ok(_) => Ok(format!("https://{domain} is set up.")),
        Err(e) => Ok(format!(
            "http://{domain} is set up, but no certificate was given. Check that the domain \
             points to this server and ports 80 and 443 are open.\n{e}"
        )),
    }
}

/// Takes away a site made here. Its certificate stays.
pub fn remove(domain: &str) -> Result<String> {
    ensure!(valid_domain(domain), "`{domain}` is not a domain name");
    let file = Path::new(AVAILABLE).join(domain);
    let text = fs::read_to_string(&file).context("This site was not made here")?;
    ensure!(ours(&text), "This site was not made here");
    let _ = fs::remove_file(Path::new(ENABLED).join(domain));
    fs::remove_file(&file)?;
    run("nginx", &["-t"])?;
    run("systemctl", &["reload", "nginx"])?;
    Ok(format!("{domain} is no longer served."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nginx_and_caddy_files_are_read() {
        let text = "# a { comment\nupstream x { server 1.1.1.1; }\nserver {\n  listen 443 ssl;\n  \
                    server_name a.example www.a.example;\n  location / { proxy_pass http://127.0.0.1:3000; }\n}\n\
                    server { listen 80; server_name b.example; root /var/www/b; }\n";
        let found = nginx_sites(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].domains, ["a.example", "www.a.example"]);
        assert_eq!(found[0].target, "http://127.0.0.1:3000");
        assert!(found[0].https && !found[1].https && !found[0].own);

        let caddy = "{\n  email a@b.c\n}\n(common) {\n  encode gzip\n}\nshop.example, www.shop.example {\n  reverse_proxy app:80\n}\n";
        let found = caddy_sites(caddy);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].target, "app:80");
    }

    #[test]
    fn a_new_site_takes_no_surprises() {
        assert!(
            config("a.example", "http://127.0.0.1:3000")
                .unwrap()
                .contains("proxy_pass")
        );
        assert!(
            config("a.example", "/var/www/a")
                .unwrap()
                .contains("root /var/www/a;")
        );
        for no in [
            "",
            "/",
            "3000",
            "/a; return 200",
            "http://x { }",
            "/var/../etc",
        ] {
            assert!(config("a.example", no).is_err(), "{no}");
        }
        assert!(valid_domain("shop.example"));
        for no in ["localhost", "a..b", "-a.example", "a.example;", "../x.y"] {
            assert!(!valid_domain(no), "{no}");
        }
    }
}
