//! A repository whose signing key was replaced by its maker: apt then stops reading it. The new
//! key is taken only from the address Tunewright knows for that maker (or from
//! `/etc/tunewright/repos.toml`), and only if it contains the very key apt says it is missing.
use crate::software::{self, Vendor};
use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// `(address, key id)` for every repository apt could not check, from the output of
/// `apt-get update`.
pub fn parse_missing(output: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in output.lines().filter(|l| l.starts_with("W: ")) {
        let url = line
            .split_whitespace()
            .map(|w| w.trim_end_matches(':'))
            .find(|w| w.starts_with("https://") || w.starts_with("http://"));
        let id = ["NO_PUBKEY ", "EXPKEYSIG "]
            .iter()
            .filter_map(|mark| line.split_once(mark))
            .filter_map(|(_, rest)| rest.split_whitespace().next())
            .find(|id| id.len() >= 16 && id.chars().all(|c| c.is_ascii_hexdigit()));
        if let (Some(url), Some(id)) = (url, id)
            && !found.iter().any(|(_, known)| known == id)
        {
            found.push((url.to_owned(), id.to_owned()));
        }
    }
    found
}

/// The keyring a sources file names for `url`: `signed-by=` in a `.list`, `Signed-By:` in a
/// `.sources`. Only the two places meant for keyrings are accepted.
pub fn keyring_in(source: &str, url: &str) -> Option<PathBuf> {
    if !source.contains(url) {
        return None;
    }
    let path = source.lines().find_map(|line| {
        let line = line.trim();
        if line.starts_with('#') {
            return None;
        }
        if let Some(value) = line.strip_prefix("Signed-By:") {
            return Some(value.trim());
        }
        let (_, rest) = line.split_once("signed-by=")?;
        line.contains(url)
            .then(|| rest.split([' ', ',', ']']).next().unwrap_or_default())
    })?;
    let path = PathBuf::from(path);
    let allowed = ["/etc/apt/keyrings", "/usr/share/keyrings"]
        .iter()
        .any(|dir| path.parent() == Some(Path::new(dir)));
    allowed.then_some(path)
}

fn find_keyring(url: &str) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir("/etc/apt/sources.list.d")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.push("/etc/apt/sources.list".into());
    files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .find_map(|text| keyring_in(&text, url))
}

fn pipe(program: &str, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("{program} is needed: install it first"))?;
    child.stdin.take().context("no input")?.write_all(input)?;
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "{program} could not read the key");
    Ok(out.stdout)
}

/// Does `gpg --with-colons --show-keys` list this key or subkey?
pub fn holds(listing: &str, id: &str) -> bool {
    listing.lines().any(|line| {
        let mut fields = line.split(':');
        matches!(fields.next(), Some("pub" | "sub" | "fpr"))
            && fields.any(|f| f.len() >= 16 && f.ends_with(id))
    })
}

fn renew(vendor: &Vendor, keyring: &Path, id: &str) -> Result<()> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            "60",
            vendor.key_url,
        ])
        .stdin(Stdio::null())
        .output()
        .context("curl is needed to fetch the signing key: install curl first")?;
    ensure!(
        out.status.success() && !out.stdout.is_empty(),
        "could not fetch the signing key from {}",
        vendor.key_url
    );
    let listing = pipe(
        "gpg",
        &["--batch", "--with-colons", "--show-keys"],
        &out.stdout,
    )?;
    ensure!(
        holds(&String::from_utf8_lossy(&listing), id),
        "the key at {} is not the one apt is missing ({id}); nothing was changed",
        vendor.key_url
    );
    let armored = out.stdout.starts_with(b"-----BEGIN PGP");
    let text_file = keyring.extension().is_some_and(|e| e == "asc");
    let key = if armored && !text_file {
        pipe("gpg", &["--batch", "--dearmor"], &out.stdout)?
    } else {
        out.stdout
    };
    if keyring.exists() {
        let mut kept = keyring.as_os_str().to_owned();
        kept.push(".tunewright-old");
        std::fs::copy(keyring, kept)?;
    }
    std::fs::write(keyring, key)?;
    std::fs::set_permissions(keyring, std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
    Ok(())
}

fn update() -> Result<String> {
    let out = Command::new("apt-get")
        .args(["-o", "DPkg::Lock::Timeout=60", "update"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()?;
    Ok(String::from_utf8_lossy(&out.stderr).into_owned())
}

/// Renews the keys of the repositories apt cannot check, then reads the lists again.
pub fn repair() -> Result<String> {
    crate::tui::ensure_root()?;
    let missing = parse_missing(&update()?);
    if missing.is_empty() {
        return Ok("Every repository key is in order.".to_owned());
    }
    let mut done = Vec::new();
    let mut left = Vec::new();
    for (url, id) in missing {
        let Some(vendor) = software::known_vendor(&url) else {
            left.push(format!(
                "{url}: not a repository Tunewright knows, renew its key by hand"
            ));
            continue;
        };
        let Some(keyring) = find_keyring(vendor.url) else {
            left.push(format!(
                "{}: its sources file names no keyring",
                vendor.name
            ));
            continue;
        };
        match renew(vendor, &keyring, &id) {
            Ok(()) => done.push(vendor.name),
            Err(e) => left.push(format!("{}: {e}", vendor.name)),
        }
    }
    let still = parse_missing(&update()?);
    ensure!(!done.is_empty(), "No key was renewed. {}", left.join("; "));
    let mut text = format!("Renewed the key of {}.", done.join(", "));
    if !still.is_empty() || !left.is_empty() {
        text.push_str(&format!(" Still not in order: {}", left.join("; ")));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_missing_key_and_its_file_are_found() {
        let out = "W: An error occurred during the signature verification. The repository is not updated. GPG error: https://apt.releases.hashicorp.com noble InRelease: The following signatures couldn't be verified because the public key is not available: NO_PUBKEY FC9CA96ACA026560\n\
                   W: Failed to fetch https://apt.releases.hashicorp.com/dists/noble/InRelease  NO_PUBKEY FC9CA96ACA026560\n";
        assert_eq!(
            parse_missing(out),
            [(
                "https://apt.releases.hashicorp.com".to_owned(),
                "FC9CA96ACA026560".to_owned()
            )]
        );
        let url = "https://apt.releases.hashicorp.com";
        let list = format!("deb [signed-by=/usr/share/keyrings/h.gpg] {url} noble main\n");
        assert_eq!(
            keyring_in(&list, url),
            Some("/usr/share/keyrings/h.gpg".into())
        );
        let elsewhere = format!("deb [signed-by=/etc/passwd] {url} noble main\n");
        assert_eq!(keyring_in(&elsewhere, url), None);
        let sources = format!("Types: deb\nURIs: {url}\nSigned-By: /etc/apt/keyrings/h.asc\n");
        assert_eq!(
            keyring_in(&sources, url),
            Some("/etc/apt/keyrings/h.asc".into())
        );
        assert!(holds(
            "pub:-:4096:1:FC9CA96ACA026560:1:::\n",
            "FC9CA96ACA026560"
        ));
        assert!(!holds("uid:-:::::::FC9CA96ACA026560\n", "FC9CA96ACA026560"));
    }
}
