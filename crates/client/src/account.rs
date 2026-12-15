//! The local account of the window: a login and a password, chosen once, asked for at every start.
//! It is a lock on this program on this computer. It does not protect the servers (their passwords
//! are never stored) and it is not sent anywhere. The password is kept only as a salted Argon2id
//! hash; forgetting it means deleting the file, which also forgets the account.
use argon2::{Algorithm, Argon2, Params, Version};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const MIN_PASSWORD: usize = 8;

pub fn file(dir: &Path) -> PathBuf {
    dir.join("account.json")
}

pub fn exists(dir: &Path) -> bool {
    file(dir).is_file()
}

/// The login of the saved account, to fill the sign-in form.
pub fn login(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file(dir)).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v["login"].as_str().map(str::to_owned)
}

fn hash(password: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    // 19 MiB, two passes: the minimum the OWASP guidance gives for Argon2id.
    let params = Params::new(19 * 1024, 2, 1, Some(32)).map_err(|e| e.to_string())?;
    let mut out = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    text.len().is_multiple_of(2).then_some(())?;
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Both sides are always compared in full, so the time says nothing about where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub fn check_new(login: &str, password: &str, repeat: &str) -> Result<(), &'static str> {
    let n = login.trim().chars().count();
    if !(3..=32).contains(&n) {
        return Err("loginLength");
    }
    if password.chars().count() < MIN_PASSWORD {
        return Err("passwordShort");
    }
    if password != repeat {
        return Err("passwordsDiffer");
    }
    Ok(())
}

/// Creates the account. It never replaces one that exists.
pub fn register(dir: &Path, login: &str, password: &str, repeat: &str) -> Result<(), String> {
    check_new(login, password, repeat).map_err(str::to_owned)?;
    if exists(dir) {
        return Err("accountExists".into());
    }
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    let record = json!({
        "login": login.trim(),
        "salt": hex(&salt),
        "hash": hex(&hash(password, &salt)?),
        "version": 1,
    });
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = file(dir);
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    crate::ssh::private(&path, 0o600).map_err(|e| e.to_string())
}

/// `Ok` only for the right login and the right password; the work is done in either case.
pub fn verify(dir: &Path, login: &str, password: &str) -> Result<(), &'static str> {
    let text = std::fs::read_to_string(file(dir)).map_err(|_| "noAccount")?;
    let v: Value = serde_json::from_str(&text).map_err(|_| "noAccount")?;
    let salt = v["salt"].as_str().and_then(unhex).ok_or("noAccount")?;
    let stored = v["hash"].as_str().and_then(unhex).ok_or("noAccount")?;
    let given = hash(password, &salt).map_err(|_| "noAccount")?;
    let login_ok = v["login"].as_str().is_some_and(|l| l == login.trim());
    if same(&given, &stored) && login_ok {
        Ok(())
    } else {
        Err("wrongLogin")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("twc-account-{name}-{}", crate::random_hex(4)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_account_is_made_once_and_opens_only_with_its_own_login_and_password() {
        let d = dir("once");
        assert!(!exists(&d));
        register(&d, " alex ", "correct horse", "correct horse").unwrap();
        assert!(exists(&d));
        assert_eq!(login(&d).as_deref(), Some("alex"));
        assert_eq!(verify(&d, "alex", "correct horse"), Ok(()));
        assert_eq!(verify(&d, "alex ", "correct horse"), Ok(()));
        assert!(verify(&d, "alex", "correct horsf").is_err());
        assert!(verify(&d, "alexa", "correct horse").is_err());
        assert_eq!(
            register(&d, "bob", "another pass", "another pass"),
            Err("accountExists".into())
        );
        // Still the first one.
        assert_eq!(verify(&d, "alex", "correct horse"), Ok(()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_file_keeps_no_password_and_a_new_salt_each_time() {
        let a = dir("salt-a");
        let b = dir("salt-b");
        register(&a, "alex", "correct horse", "correct horse").unwrap();
        register(&b, "alex", "correct horse", "correct horse").unwrap();
        let (ta, tb) = (
            std::fs::read_to_string(file(&a)).unwrap(),
            std::fs::read_to_string(file(&b)).unwrap(),
        );
        assert!(!ta.contains("correct horse"));
        assert_ne!(ta, tb, "the same password must not give the same record");
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn weak_or_mismatched_input_is_refused_before_anything_is_written() {
        let d = dir("weak");
        assert_eq!(
            check_new("al", "correct horse", "correct horse"),
            Err("loginLength")
        );
        assert_eq!(check_new("alex", "short", "short"), Err("passwordShort"));
        assert_eq!(
            check_new("alex", "correct horse", "correct horsf"),
            Err("passwordsDiffer")
        );
        assert!(register(&d, "alex", "short", "short").is_err());
        assert!(!exists(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hex_text_round_trips_and_damaged_text_is_refused() {
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])), Some(vec![0, 1, 254, 255]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
    }
}
