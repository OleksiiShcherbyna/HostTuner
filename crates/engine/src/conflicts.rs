//! Conservative ownership checks shared by preview and the locked apply path.
use std::{collections::BTreeMap, ffi::CString, fs, path::Path};

#[derive(serde::Serialize, Clone, Debug, Default)]
pub struct Conflicts {
    pub tuned: bool,
    pub sysctl: BTreeMap<String, String>,
    pub unreadable: Option<String>,
}

impl Conflicts {
    pub fn inspect(root: &Path) -> Self {
        let mut result = Self {
            tuned: root.join("run/tuned/tuned.pid").exists()
                || (root == Path::new("/")
                    && std::process::Command::new("/usr/bin/systemctl")
                        .args(["is-active", "--quiet", "tuned.service"])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .is_ok_and(|s| s.success())),
            ..Self::default()
        };
        if let Err(error) = result.read_files(root) {
            result.unreadable = Some(format!("Could not check /etc/sysctl.d — {error}"));
        }
        result
    }

    fn read_files(&mut self, root: &Path) -> anyhow::Result<()> {
        let dir = root.join("etc/sysctl.d");
        if !dir.try_exists()? {
            return Ok(());
        }
        anyhow::ensure!(!dir.is_symlink(), "the directory is a symlink");
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "conf") {
                continue;
            }
            for (key, name) in [
                ("vm.swappiness", crate::apply::SWAP_FILE),
                ("net.core.somaxconn", crate::apply::WEB_FILE),
            ] {
                if path.ends_with(name) {
                    self.sysctl.insert(
                        key.into(),
                        format!(
                            "File {} already exists. Overwriting is forbidden.",
                            path.display()
                        ),
                    );
                }
            }
            if path.is_symlink() && fs::read_link(&path)? == Path::new("/dev/null") {
                continue;
            }
            anyhow::ensure!(path.is_file(), "unusual file {}", path.display());
            for (n, line) in fs::read_to_string(&path)?.lines().enumerate() {
                let line = line.trim_start();
                if line.starts_with(['#', ';']) {
                    continue;
                }
                let Some((name, _)) = line.split_once('=') else {
                    continue;
                };
                let pattern = name
                    .trim()
                    .trim_start_matches('-')
                    .trim_start_matches('/')
                    .replace('.', "/");
                let pattern = CString::new(pattern)?;
                for (key, target) in [
                    ("vm.swappiness", c"vm/swappiness"),
                    ("net.core.somaxconn", c"net/core/somaxconn"),
                ] {
                    // SAFETY: both C strings are valid and NUL-terminated and live through the call.
                    // FNM_PATHNAME keeps a match from crossing path components.
                    if unsafe {
                        libc::fnmatch(pattern.as_ptr(), target.as_ptr(), libc::FNM_PATHNAME)
                    } == 0
                    {
                        self.sysctl.insert(
                            key.into(),
                            format!("Parameter is set in {} (line {})", path.display(), n + 1),
                        );
                    }
                }
            }
        }
        Ok(())
    }

    pub fn reason(&self, key: &str) -> Option<&str> {
        if self.tuned {
            return Some("TuneD detected. It may change these settings again.");
        }
        if key.contains(':') {
            return None;
        }
        self.unreadable
            .as_deref()
            .or_else(|| self.sysctl.get(key).map(String::as_str))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HostScan, build_plan, profiles, report};
    #[test]
    fn recognizes_config_forms_and_tuned_without_changing_files() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("etc/sysctl.d");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("20-admin.conf");
        let data = "# vm.swappiness = 80\n; vm.swappiness = 20\n-net/core/somaxconn = 128\n";
        fs::write(&p, data).unwrap();
        let first = Conflicts::inspect(root.path());
        assert!(first.reason("vm.swappiness").is_none());
        assert!(
            first
                .reason("net.core.somaxconn")
                .unwrap()
                .contains("20-admin.conf")
        );
        assert_eq!(fs::read_to_string(&p).unwrap(), data);
        fs::write(&p, "vm.swap* = 50\n").unwrap();
        assert!(
            Conflicts::inspect(root.path())
                .reason("vm.swappiness")
                .is_some()
        );
        fs::create_dir_all(root.path().join("run/tuned")).unwrap();
        fs::write(root.path().join("run/tuned/tuned.pid"), "123").unwrap();
        let conflicts = Conflicts::inspect(root.path());
        assert!(conflicts.reason("block:vda").unwrap().contains("TuneD"));
        assert!(conflicts.reason("cpu:cpu0").is_some());
    }

    #[test]
    fn categories_include_only_safe_actions_in_the_executable_plan() {
        let profile = profiles::builtin("low-latency").unwrap();
        let mut scan = HostScan {
            supported_platform: true,
            ..Default::default()
        };
        scan.sysctls
            .insert("net.core.somaxconn".into(), "4096".into());
        scan.sysctls.insert("vm.swappiness".into(), "60".into());
        scan.conflicts
            .sysctl
            .insert("vm.swappiness".into(), "other.conf".into());
        scan.io_schedulers.insert("vda".into(), "none".into());
        scan.io_scheduler_options
            .insert("vda".into(), vec!["none".into(), "mq-deadline".into()]);
        scan.disk_rotational.insert("vda".into(), true);
        let plan = build_plan(&profile, &scan);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].key, "block:vda");
        let report = report::render_profile(&profile, &scan, &plan);
        for heading in [
            "Apply (1)",
            "Already configured (1)",
            "Not supported (1)",
            "Dangerous — skipped (1)",
            "other.conf",
        ] {
            assert!(report.contains(heading), "{report}");
        }
    }
}
