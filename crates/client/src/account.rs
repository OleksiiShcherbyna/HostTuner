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

fn read_record(dir: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file(dir)).ok()?).ok()
}

fn write_record(dir: &Path, record: &Value) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = file(dir);
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    crate::ssh::private(&path, 0o600).map_err(|e| e.to_string())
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
    write_record(dir, &record)
}

// ---- "remember me": a random token. Its hash is in the account file; the token itself is kept
// in the login keychain on a Mac, and in a private file of the folder elsewhere. Whoever can read
// that place can open the program, so it is a choice of the person, off unless ticked.

const KEYCHAIN_SERVICE: &str = "com.hosttuner.htc";
/// The name before the rename; a token kept then still opens the program.
const OLD_KEYCHAIN_SERVICE: &str = "com.tunewright.twc";

fn token_file(dir: &Path) -> PathBuf {
    dir.join("remember.token")
}

fn store_token(dir: &Path, token: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        let ok = std::process::Command::new("security")
            .args([
                "add-generic-password",
                "-U",
                "-a",
                "remember",
                "-s",
                KEYCHAIN_SERVICE,
                "-w",
                token,
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return Ok(());
        }
        // No keychain to use: the private file below is the way left.
    }
    let path = token_file(dir);
    std::fs::write(&path, token).map_err(|e| e.to_string())?;
    crate::ssh::private(&path, 0o600).map_err(|e| e.to_string())
}

fn load_token(dir: &Path) -> Option<String> {
    if cfg!(target_os = "macos") {
        for service in [KEYCHAIN_SERVICE, OLD_KEYCHAIN_SERVICE] {
            let Ok(out) = std::process::Command::new("security")
                .args([
                    "find-generic-password",
                    "-a",
                    "remember",
                    "-s",
                    service,
                    "-w",
                ])
                .stderr(std::process::Stdio::null())
                .output()
            else {
                break;
            };
            if out.status.success() {
                return Some(String::from_utf8_lossy(&out.stdout).trim().to_owned());
            }
        }
    }
    std::fs::read_to_string(token_file(dir))
        .ok()
        .map(|t| t.trim().to_owned())
}

fn clear_token(dir: &Path) {
    if cfg!(target_os = "macos") {
        for service in [KEYCHAIN_SERVICE, OLD_KEYCHAIN_SERVICE] {
            let _ = std::process::Command::new("security")
                .args(["delete-generic-password", "-a", "remember", "-s", service])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
    let _ = std::fs::remove_file(token_file(dir));
}

/// Stay signed in on this computer: from the next start the program opens without the form.
pub fn remember(dir: &Path) -> Result<(), String> {
    let mut record = read_record(dir).ok_or("noAccount")?;
    let token = crate::random_hex(32);
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    record["remember"] = json!({"salt": hex(&salt), "hash": hex(&hash(&token, &salt)?)});
    store_token(dir, &token)?;
    write_record(dir, &record)
}

/// Is the kept token the one this account made?
pub fn signed_in_before(dir: &Path) -> bool {
    let (Some(record), Some(token)) = (read_record(dir), load_token(dir)) else {
        return false;
    };
    let (Some(salt), Some(stored)) = (
        record["remember"]["salt"].as_str().and_then(unhex),
        record["remember"]["hash"].as_str().and_then(unhex),
    ) else {
        return false;
    };
    hash(&token, &salt).is_ok_and(|given| same(&given, &stored))
}

/// Ask for the login and password again at the next start.
pub fn forget(dir: &Path) {
    clear_token(dir);
    if let Some(mut record) = read_record(dir)
        && record.get("remember").is_some()
    {
        record.as_object_mut().map(|o| o.remove("remember"));
        let _ = write_record(dir, &record);
    }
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

// ---- wrong tries are counted on disk, so that closing the program does not start again at zero

fn tries_file(dir: &Path) -> PathBuf {
    dir.join("sign-in-tries.json")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How long a wrong try makes a person wait: nothing for the first two, then 1, 2, 4 ... 30 s.
pub fn wait_after(fails: u32) -> u64 {
    if fails < 3 {
        0
    } else {
        (1u64 << (fails - 3).min(5)).min(30)
    }
}

/// Seconds still to wait before the next try (0 when free to try).
pub fn locked_for(dir: &Path) -> u64 {
    let Some(v) = std::fs::read_to_string(tries_file(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return 0;
    };
    let fails = v["fails"].as_u64().unwrap_or(0) as u32;
    let at = v["at"].as_u64().unwrap_or(0);
    (at + wait_after(fails)).saturating_sub(now())
}

pub fn note_failure(dir: &Path) -> u32 {
    let fails = std::fs::read_to_string(tries_file(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["fails"].as_u64())
        .unwrap_or(0) as u32
        + 1;
    let _ = std::fs::write(
        tries_file(dir),
        json!({"fails": fails, "at": now()}).to_string(),
    );
    fails
}

pub fn clear_failures(dir: &Path) {
    let _ = std::fs::remove_file(tries_file(dir));
}

#[cfg(test)]
mod tests {
    #[test]
    fn waiting_grows_from_the_third_wrong_try_and_survives_a_restart() {
        assert_eq!(super::wait_after(2), 0);
        assert_eq!(super::wait_after(3), 1);
        assert_eq!(super::wait_after(5), 4);
        assert_eq!(super::wait_after(40), 30);
        let d = std::env::temp_dir().join(format!("twc-tries-{}", crate::random_hex(4)));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(super::locked_for(&d), 0);
        for _ in 0..6 {
            super::note_failure(&d);
        }
        assert!(super::locked_for(&d) > 0);
        super::clear_failures(&d);
        assert_eq!(super::locked_for(&d), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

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
    fn a_remembered_sign_in_lasts_until_it_is_forgotten() {
        // Where the token is kept differs by system; the flow is the same. On a Mac this test
        // would touch the real keychain, so it is for the file kept elsewhere.
        if cfg!(target_os = "macos") {
            return;
        }
        let d = dir("remember");
        assert!(!signed_in_before(&d));
        register(&d, "alex", "correct horse", "correct horse").unwrap();
        assert!(!signed_in_before(&d), "not until asked for");
        remember(&d).unwrap();
        assert!(signed_in_before(&d));
        let text = std::fs::read_to_string(file(&d)).unwrap();
        let token = std::fs::read_to_string(token_file(&d)).unwrap();
        assert!(
            !text.contains(token.trim()),
            "the account file holds only a hash"
        );
        // A token of another account, or a damaged one, opens nothing.
        std::fs::write(token_file(&d), "0".repeat(64)).unwrap();
        assert!(!signed_in_before(&d));
        remember(&d).unwrap();
        assert!(signed_in_before(&d));
        forget(&d);
        assert!(!signed_in_before(&d));
        assert!(!token_file(&d).exists());
        // The password still works after forgetting.
        assert_eq!(verify(&d, "alex", "correct horse"), Ok(()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hex_text_round_trips_and_damaged_text_is_refused() {
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])), Some(vec![0, 1, 254, 255]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
    }
}
