//! A new SSH key pair, made on the person's own computer: the private half never leaves it, and
//! only the public line goes to a server.
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Makes `tunewright-<name>` (ed25519) in `dir` and returns its path and the public line.
/// An existing key is never overwritten.
pub fn generate(dir: &Path, name: &str, passphrase: &str) -> Result<(PathBuf, String), String> {
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if !plain {
        return Err("The name may contain letters, digits, dot, dash and underscore".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("tunewright-{name}"));
    if path.exists() || path.with_extension("pub").exists() {
        return Err(format!("{} already exists", path.display()));
    }
    let out = crate::quiet(&mut Command::new("ssh-keygen"))
        .args(["-q", "-t", "ed25519", "-C", name, "-N", passphrase, "-f"])
        .arg(&path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run ssh-keygen: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    // `with_extension` would cut a name with a dot in it.
    let public =
        std::fs::read_to_string(format!("{}.pub", path.display())).map_err(|e| e.to_string())?;
    Ok((path, public.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_made_once() {
        let dir = std::env::temp_dir().join(format!("tw-keys-{}", crate::random_hex(8)));
        let (path, public) = generate(&dir, "a.b", "").unwrap();
        assert!(public.starts_with("ssh-ed25519 ") && public.ends_with(" a.b"));
        assert!(path.ends_with("tunewright-a.b") && path.is_file());
        assert!(generate(&dir, "a.b", "").is_err(), "never overwritten");
        assert!(generate(&dir, "../x", "").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
