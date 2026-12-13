//! Guard for validator secrets. Every file read in the node modules goes through `read_text`,
//! which refuses key, keystore, wallet, password and JWT paths. Raw command lines are never kept.
use std::{io, path::Path};

const MARKERS: [&str; 14] = [
    "keystore",
    "validator_keys",
    "validators",
    "wallet",
    "secret",
    "password",
    "passwd",
    "jwt",
    "nodekey",
    "node-key",
    "private",
    "mnemonic",
    "slashing_protection",
    "signing",
];

/// True if any part of the path looks like validator key material or a credential.
pub fn is_secret_path(path: &Path) -> bool {
    let text = path.to_string_lossy().to_lowercase();
    MARKERS.iter().any(|m| text.contains(m))
        || text.ends_with(".key")
        || text.ends_with(".pem")
        || text.ends_with(".json") && text.contains("keystore")
}

#[cfg(test)]
thread_local! {
    pub static ATTEMPTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The only way node code reads files. Secret paths are refused before any open call.
pub fn read_text(path: &Path) -> io::Result<String> {
    #[cfg(test)]
    ATTEMPTS.with(|a| a.borrow_mut().push(path.display().to_string()));
    if is_secret_path(path) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to read a path that may hold validator secrets",
        ));
    }
    std::fs::read_to_string(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_material_paths_are_secret() {
        for p in [
            "/var/lib/lighthouse/validators/0xabc/voting-keystore.json",
            "/data/geth/keystore/UTC--2024",
            "/home/eth/.eth2validators/wallets",
            "/etc/jwtsecret",
            "/data/geth/geth/nodekey",
            "/root/password.txt",
            "/data/validator_keys/deposit_data.json",
            "/srv/x/signing.key",
        ] {
            assert!(is_secret_path(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn ordinary_paths_are_not_secret() {
        for p in [
            "/proc/meminfo",
            "/sys/block/nvme0n1/queue/rotational",
            "/data/geth/chaindata",
        ] {
            assert!(!is_secret_path(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn secret_files_are_refused_even_if_readable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("keystore-canary.json");
        std::fs::write(&file, "CANARY-PRIVATE-KEY").unwrap();
        let err = read_text(&file).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let ok = dir.path().join("plain.txt");
        std::fs::write(&ok, "fine").unwrap();
        assert_eq!(read_text(&ok).unwrap(), "fine");
    }
}
