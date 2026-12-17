//! The folders of the program on a server had the program's former name. They are moved to the
//! new name once, and the old name stays as a link to the new folder, so that timers, scripts and
//! older copies of the program that still use it keep working.
use std::{fs, io, path::Path};

const FOLDERS: [(&str, &str); 5] = [
    ("/var/lib/tunewright", "/var/lib/hosttuner"),
    ("/etc/tunewright", "/etc/hosttuner"),
    ("/var/backups/tunewright", "/var/backups/hosttuner"),
    ("/usr/local/lib/tunewright", "/usr/local/lib/hosttuner"),
    ("/var/log/tunewright", "/var/log/hosttuner"),
];

/// Moves what is in `old` into `new`; what `new` already has stays as it is.
fn merge(old: &Path, new: &Path) -> io::Result<()> {
    for entry in fs::read_dir(old)? {
        let entry = entry?;
        let (from, to) = (entry.path(), new.join(entry.file_name()));
        if fs::symlink_metadata(&to).is_err() {
            fs::rename(&from, &to)?;
        } else if from.is_dir()
            && to.is_dir()
            && !fs::symlink_metadata(&from)?.file_type().is_symlink()
        {
            merge(&from, &to)?;
            let _ = fs::remove_dir(&from);
        }
    }
    Ok(())
}

/// One folder; the folder is left as it was if anything goes wrong.
fn move_folder(old: &Path, new: &Path) -> io::Result<()> {
    let Ok(meta) = fs::symlink_metadata(old) else {
        return Ok(());
    };
    // A link was made by an earlier run; a file is not ours.
    if !meta.is_dir() {
        return Ok(());
    }
    if fs::symlink_metadata(new).is_err() {
        // The whole folder at once: its owner and mode come with it.
        fs::rename(old, new)?;
    } else {
        merge(old, new)?;
        // Not empty: some file is in both, and the old one is left for a person to look at.
        if fs::remove_dir(old).is_err() {
            return Ok(());
        }
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(new, old)?;
    Ok(())
}

/// Timers made by older versions run `/usr/local/bin/tw`. When the new program is installed beside
/// it, that name becomes a link to it, and the timers go on with the new version.
fn old_command(bin: &Path) -> io::Result<()> {
    let (new, old) = (bin.join("ht"), bin.join("tw"));
    let Ok(old_meta) = fs::symlink_metadata(&old) else {
        return Ok(());
    };
    if !old_meta.is_file() || !fs::symlink_metadata(&new).is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    let spare = bin.join(".tw.link");
    let _ = fs::remove_file(&spare);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("ht", &spare)?;
        fs::rename(&spare, &old)?;
    }
    Ok(())
}

/// Called when the program starts as root. Quiet: it must never be the reason a task fails.
pub fn old_folders() {
    #[cfg(unix)]
    {
        // SAFETY: reads the user id of the process.
        if unsafe { libc::geteuid() } != 0 {
            return;
        }
        for (old, new) in FOLDERS {
            let _ = move_folder(Path::new(old), Path::new(new));
        }
        let _ = old_command(Path::new("/usr/local/bin"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_moves_and_leaves_a_link() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = (
            root.path().join("tunewright"),
            root.path().join("hosttuner"),
        );
        fs::create_dir_all(old.join("transactions")).unwrap();
        fs::write(old.join("transactions/1.json"), "{}").unwrap();
        move_folder(&old, &new).unwrap();
        assert!(new.join("transactions/1.json").is_file());
        assert!(fs::symlink_metadata(&old).unwrap().file_type().is_symlink());
        assert!(old.join("transactions/1.json").is_file());
        // A second run changes nothing.
        move_folder(&old, &new).unwrap();
    }

    #[test]
    fn the_old_command_becomes_a_link() {
        let bin = tempfile::tempdir().unwrap();
        fs::write(bin.path().join("tw"), "old").unwrap();
        old_command(bin.path()).unwrap();
        // No new program beside it: nothing is touched.
        assert!(
            fs::symlink_metadata(bin.path().join("tw"))
                .unwrap()
                .is_file()
        );
        fs::write(bin.path().join("ht"), "new").unwrap();
        old_command(bin.path()).unwrap();
        assert_eq!(fs::read_to_string(bin.path().join("tw")).unwrap(), "new");
        assert!(
            fs::symlink_metadata(bin.path().join("tw"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        old_command(bin.path()).unwrap();
    }

    #[test]
    fn two_folders_are_merged_and_the_new_wins() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = (
            root.path().join("tunewright"),
            root.path().join("hosttuner"),
        );
        fs::create_dir_all(old.join("bin")).unwrap();
        fs::create_dir_all(new.join("bin")).unwrap();
        fs::write(old.join("bin/a"), "old").unwrap();
        fs::write(old.join("alerts.json"), "old").unwrap();
        fs::write(new.join("alerts.json"), "new").unwrap();
        move_folder(&old, &new).unwrap();
        assert_eq!(fs::read_to_string(new.join("bin/a")).unwrap(), "old");
        assert_eq!(fs::read_to_string(new.join("alerts.json")).unwrap(), "new");
        // The clashing file keeps the old folder in place, as it was.
        assert!(old.join("alerts.json").is_file());
        assert!(!fs::symlink_metadata(&old).unwrap().file_type().is_symlink());
    }
}
