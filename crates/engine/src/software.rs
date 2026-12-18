//! A short catalogue of tools people install on a new server, and which of them are present.
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

const CLOUDS: &str = "Clouds and infrastructure";
const CUSTOM: &str = "Your repositories";

/// Repositories added by the administrator of this server.
pub const CUSTOM_FILE: &str = "/etc/hosttuner/repos.toml";

/// Snap packages for tools whose maker publishes no apt repository:
/// (name, apt package that replaces it where one exists, description, program it provides)
const SNAPS: &[(&str, &str, &str, &str)] = &[(
    "aws-cli",
    "awscli",
    "aws, for Amazon Web Services (official snap)",
    "/snap/bin/aws",
)];

pub fn is_snap(name: &str) -> bool {
    SNAPS.iter().any(|s| s.0 == name)
}

/// An official repository of the maker, used for tools the distribution does not carry or
/// carries only in an old version.
pub struct Vendor {
    pub id: &'static str,
    pub name: &'static str,
    pub key_url: &'static str,
    pub url: &'static str,
    /// Releases the repository publishes. `{codename}` in `source` stands for them.
    pub codenames: &'static [&'static str],
    /// Suite and component, as written in the sources list.
    pub source: &'static str,
    pub packages: &'static [(&'static str, &'static str)],
}

pub const VENDORS: &[Vendor] = &[
    Vendor {
        id: "hashicorp",
        name: "HashiCorp",
        key_url: "https://apt.releases.hashicorp.com/gpg",
        url: "https://apt.releases.hashicorp.com",
        codenames: &["noble", "trixie"],
        source: "{codename} main",
        packages: &[
            ("terraform", "infrastructure as code for any cloud"),
            ("packer", "builds machine images"),
            ("vault", "secrets management"),
        ],
    },
    Vendor {
        id: "google-cloud",
        name: "Google Cloud",
        key_url: "https://packages.cloud.google.com/apt/doc/apt-key.gpg",
        url: "https://packages.cloud.google.com/apt",
        codenames: &["noble", "trixie"],
        source: "cloud-sdk main",
        packages: &[("google-cloud-cli", "gcloud, for Google Cloud (large)")],
    },
    Vendor {
        id: "azure",
        name: "Microsoft",
        key_url: "https://packages.microsoft.com/keys/microsoft.asc",
        url: "https://packages.microsoft.com/repos/azure-cli/",
        codenames: &["noble"],
        source: "{codename} main",
        packages: &[("azure-cli", "az, for Microsoft Azure (large)")],
    },
    Vendor {
        id: "kubernetes",
        name: "Kubernetes",
        key_url: "https://pkgs.k8s.io/core:/stable:/v1.37/deb/Release.key",
        url: "https://pkgs.k8s.io/core:/stable:/v1.37/deb/",
        codenames: &["noble", "trixie"],
        source: "/",
        packages: &[("kubectl", "controls Kubernetes clusters")],
    },
    Vendor {
        id: "helm",
        name: "Helm",
        key_url: "https://packages.buildkite.com/helm-linux/helm-debian/gpgkey",
        url: "https://packages.buildkite.com/helm-linux/helm-debian/any/",
        codenames: &["noble", "trixie"],
        source: "any main",
        packages: &[("helm", "installs applications into Kubernetes")],
    },
];

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CustomFile {
    #[serde(default)]
    repo: Vec<CustomRepo>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CustomRepo {
    name: String,
    key_url: String,
    url: String,
    /// Suite and component; `{codename}` stands for the release.
    source: String,
    codenames: Vec<String>,
    /// Package name to a short description.
    packages: BTreeMap<String, String>,
}

/// Turns a string into a `&'static str` by leaking it. This is deliberate and bounded: the custom
/// repositories are parsed once per process (see the `OnceLock` below), so the leak is the size of
/// `repos.toml` and does not grow.
fn keep(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn parse_custom(text: &str) -> Result<Vec<Vendor>> {
    let file: CustomFile = toml::from_str(text).context("could not parse repos.toml")?;
    let address = |u: &str| {
        u.starts_with("https://")
            && u.chars()
                .all(|c| c.is_ascii_graphic() && c != '[' && c != ']')
    };
    file.repo
        .into_iter()
        .map(|r| {
            let id: String = r
                .name
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect();
            anyhow::ensure!(!id.is_empty(), "a repository needs a name");
            anyhow::ensure!(
                address(&r.url) && address(&r.key_url),
                "{}: url and key_url must be https addresses without spaces",
                r.name
            );
            let host = r.url["https://".len()..]
                .split('/')
                .next()
                .unwrap_or_default();
            // The pin would push the distribution's own packages aside.
            anyhow::ensure!(
                !host.ends_with("ubuntu.com") && !host.ends_with("debian.org"),
                "{}: the distribution's own servers cannot be added here",
                r.name
            );
            anyhow::ensure!(
                r.source
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || " -_./{}".contains(c)),
                "{}: unexpected characters in source",
                r.name
            );
            anyhow::ensure!(
                !r.packages.is_empty() && r.packages.keys().all(|n| crate::updates::valid_name(n)),
                "{}: packages must list valid package names",
                r.name
            );
            let packages: Vec<(&'static str, &'static str)> = r
                .packages
                .into_iter()
                .map(|(n, about)| {
                    let about: String = about.chars().filter(|c| !c.is_control()).collect();
                    (keep(n), keep(about))
                })
                .collect();
            let codenames: Vec<&'static str> = r.codenames.into_iter().map(keep).collect();
            Ok(Vendor {
                id: keep(format!("custom-{id}")),
                name: keep(r.name.chars().filter(|c| !c.is_control()).collect()),
                key_url: keep(r.key_url),
                url: keep(r.url),
                codenames: Box::leak(codenames.into_boxed_slice()),
                source: keep(r.source),
                packages: Box::leak(packages.into_boxed_slice()),
            })
        })
        .collect()
}

fn load_custom() -> Result<Vec<Vendor>> {
    let path = Path::new(CUSTOM_FILE);
    if !path.exists() {
        return Ok(Vec::new());
    }
    // Whoever can write this file chooses what root installs.
    crate::monitor::only_root_can_change(path)?;
    parse_custom(&fs::read_to_string(path)?)
}

/// The built-in makers and the administrator's own repositories, read once.
/// The maker whose repository serves this address.
pub fn known_vendor(url: &str) -> Option<&'static Vendor> {
    vendors().0.iter().copied().find(|v| {
        url.strip_prefix(v.url)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn vendors() -> &'static (Vec<&'static Vendor>, Option<String>) {
    static ALL: OnceLock<(Vec<&'static Vendor>, Option<String>)> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<&'static Vendor> = VENDORS.iter().collect();
        match load_custom() {
            Ok(custom) => {
                all.extend(Vec::leak(custom).iter());
                (all, None)
            }
            Err(error) => (all, Some(format!("{error:#}"))),
        }
    })
}

fn codename() -> String {
    fs::read_to_string("/etc/os-release")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VERSION_CODENAME="))
        .unwrap_or_default()
        .trim_matches('"')
        .to_owned()
}

fn list_path(root: &Path, vendor: &Vendor) -> PathBuf {
    root.join(format!(
        "etc/apt/sources.list.d/tunewright-{}.list",
        vendor.id
    ))
}

/// The repositories these packages need that are not connected yet.
pub fn needed_in(root: &Path, release: &str, names: &[String]) -> Vec<&'static Vendor> {
    vendors()
        .0
        .iter()
        .copied()
        .filter(|v| {
            v.codenames.contains(&release)
                && v.packages.iter().any(|p| names.iter().any(|n| n == p.0))
                && !list_path(root, v).exists()
        })
        .collect()
}

pub fn needed(names: &[String]) -> Vec<&'static Vendor> {
    needed_in(Path::new("/"), &codename(), names)
}

/// The key, the source and a pin that keeps the repository away from everything else.
pub fn repository_files(vendor: &Vendor, release: &str, armored: bool) -> [(PathBuf, String); 2] {
    let key = format!(
        "/etc/apt/keyrings/tunewright-{}.{}",
        vendor.id,
        if armored { "asc" } else { "gpg" }
    );
    let host = vendor
        .url
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or_default();
    let names: Vec<&str> = vendor.packages.iter().map(|p| p.0).collect();
    [
        (
            PathBuf::from(format!(
                "etc/apt/sources.list.d/tunewright-{}.list",
                vendor.id
            )),
            format!(
                "# Managed by HostTuner\ndeb [signed-by={key}] {} {}\n",
                vendor.url,
                vendor.source.replace("{codename}", release)
            ),
        ),
        (
            PathBuf::from(format!("etc/apt/preferences.d/tunewright-{}", vendor.id)),
            // Priority 1 never replaces what the distribution installed.
            format!(
                "Package: *\nPin: origin {host}\nPin-Priority: 1\n\nPackage: {}\nPin: origin {host}\nPin-Priority: 500\n",
                names.join(" ")
            ),
        ),
    ]
}

fn create(path: &Path, content: &[u8]) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .open(path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    file.write_all(content)?;
    // apt reads these as an unprivileged user.
    file.set_permissions(fs::Permissions::from_mode(0o644))?;
    Ok(())
}

/// Connect the repositories the packages need and refresh the lists. Returns the files it
/// added; on any failure they are removed again, so apt keeps working.
pub fn connect(names: &[String], log: &mut fs::File) -> Result<()> {
    let vendors = needed(names);
    if vendors.is_empty() {
        return Ok(());
    }
    let release = codename();
    let mut added: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<()> {
        for vendor in &vendors {
            writeln!(
                log,
                "Connecting the {} repository {}",
                vendor.name, vendor.url
            )?;
            let key = Command::new("curl")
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
            anyhow::ensure!(
                key.status.success() && !key.stdout.is_empty(),
                "could not fetch the signing key of {}: {}",
                vendor.name,
                String::from_utf8_lossy(&key.stderr).trim()
            );
            let armored = key.stdout.starts_with(b"-----BEGIN PGP");
            let path = PathBuf::from(format!(
                "/etc/apt/keyrings/tunewright-{}.{}",
                vendor.id,
                if armored { "asc" } else { "gpg" }
            ));
            added.push(path.clone());
            create(&path, &key.stdout)?;
            for (file, content) in repository_files(vendor, &release, armored) {
                let path = Path::new("/").join(file);
                added.push(path.clone());
                create(&path, content.as_bytes())?;
            }
        }
        let status = Command::new("apt-get")
            .args(["-o", "DPkg::Lock::Timeout=60", "update", "--error-on=any"])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log.try_clone()?)
            .status()?;
        anyhow::ensure!(status.success(), "apt could not read the new repository");
        Ok(())
    })();
    if result.is_err() {
        for path in added {
            let _ = fs::remove_file(path);
        }
    }
    result
}

/// (category, [(package, what it gives you)])
pub const CATALOG: &[(&str, &[(&str, &str)])] = &[
    (
        "Files and editors",
        &[
            ("mc", "Midnight Commander, a two-panel file manager"),
            ("nano", "a simple editor"),
            ("vim", "the vim editor"),
            (
                "micro",
                "an editor with the usual shortcuts and mouse support",
            ),
            ("tmux", "keeps sessions running after you disconnect"),
            ("screen", "the older session keeper"),
            ("ncdu", "shows what fills the disk"),
            ("tree", "prints directories as a tree"),
            ("ripgrep", "fast search in files (rg)"),
            ("fd-find", "fast search for files (fdfind)"),
            ("bat", "cat with colors (batcat)"),
            ("fzf", "fuzzy finder for lists and history"),
            ("jq", "reads and filters JSON"),
            ("rsync", "copies only what changed"),
            ("zip", "creates zip archives"),
            ("unzip", "unpacks zip archives"),
        ],
    ),
    (
        CLOUDS,
        &[
            ("ansible", "configures many servers over SSH"),
            ("awscli", "aws, for Amazon Web Services"),
            ("azure-cli", "az, for Microsoft Azure (large)"),
            ("rclone", "syncs files with cloud storage"),
            ("s3cmd", "works with S3 compatible storage"),
            ("gh", "GitHub from the command line"),
        ],
    ),
    (
        "Monitoring",
        &[
            ("htop", "processes and CPU load"),
            ("btop", "a graphical resource monitor"),
            ("atop", "load history, including past minutes"),
            ("iotop", "which processes use the disk"),
            ("iftop", "traffic per connection"),
            ("nload", "network speed graph"),
            ("sysstat", "iostat, mpstat, sar"),
            ("glances", "one screen with everything"),
        ],
    ),
    (
        "Network",
        &[
            ("iproute2", "ss and ip: sockets, addresses, routes"),
            ("lsof", "which process holds a file or a port"),
            ("mtr-tiny", "mtr: traceroute and ping in one"),
            ("bind9-dnsutils", "dig and nslookup"),
            ("whois", "who owns a domain or an address"),
            ("iputils-ping", "ping: does a host answer"),
            ("openssl", "TLS tools and certificate checks"),
            ("traceroute", "the route to a host"),
            ("net-tools", "netstat and ifconfig"),
            ("tcpdump", "captures packets"),
            ("nmap", "scans ports; only on hosts you may test"),
            ("iperf3", "measures network speed"),
            ("curl", "talks HTTP from the command line"),
            ("wget", "downloads files"),
        ],
    ),
    (
        "Containers",
        &[
            (
                "docker.io",
                "Docker from the distribution; starts a daemon and changes firewall rules",
            ),
            ("docker-compose-v2", "docker compose (Ubuntu)"),
            ("docker-compose", "docker compose (Debian)"),
            ("podman", "containers without a daemon"),
        ],
    ),
    (
        "Development",
        &[
            ("git", "version control"),
            ("build-essential", "compiler and make"),
            ("python3-pip", "installs Python packages"),
            ("python3-venv", "Python virtual environments"),
        ],
    ),
    (
        "Security and maintenance",
        &[
            ("ufw", "a simple firewall; installing does not switch it on"),
            (
                "fail2ban",
                "blocks addresses that guess passwords; starts a service",
            ),
            ("unattended-upgrades", "installs security updates by itself"),
            ("needrestart", "finds services that need a restart"),
        ],
    ),
    (
        "Web and data",
        &[
            ("nginx", "web server; starts at once on port 80"),
            ("haproxy", "load balancer and proxy; starts a service"),
            ("certbot", "free TLS certificates"),
            ("goaccess", "reads web server logs as a live report"),
            ("postgresql-client", "psql"),
            ("mariadb-client", "mysql, for MariaDB and MySQL servers"),
            ("redis-tools", "redis-cli"),
            ("sqlite3", "a small database in one file"),
        ],
    ),
    (
        "Sysadmin",
        &[
            ("lynis", "audits the security of the whole system"),
            ("auditd", "records who touched which file; starts a service"),
            ("rkhunter", "looks for rootkits"),
            ("chkrootkit", "a second rootkit check"),
            ("aide", "notices changed system files"),
            ("debsums", "checks installed files against their packages"),
            ("logwatch", "a daily summary of the logs"),
            ("lnav", "reads and searches logs in the terminal"),
            ("strace", "shows what a process asks the system for"),
            ("ltrace", "shows the library calls of a process"),
            ("etckeeper", "keeps /etc in git"),
            ("apparmor-utils", "tools for AppArmor profiles"),
            ("acl", "getfacl and setfacl"),
            (
                "chrony",
                "keeps the clock right; replaces other time services",
            ),
        ],
    ),
    (
        "Storage and hardware",
        &[
            ("smartmontools", "disk health (SMART)"),
            ("nvme-cli", "health of NVMe disks"),
            ("hdparm", "disk settings and speed test"),
            ("parted", "disk partitions"),
            ("lvm2", "logical volumes"),
            ("mdadm", "software RAID"),
            ("ethtool", "network card settings and speed"),
            ("lshw", "lists the hardware"),
            ("dmidecode", "reads the BIOS tables"),
            ("pciutils", "lspci"),
            ("usbutils", "lsusb"),
            ("nfs-common", "mounts NFS shares"),
            ("cifs-utils", "mounts Windows shares"),
        ],
    ),
    (
        "Backups",
        &[
            ("restic", "encrypted, deduplicated backups"),
            ("borgbackup", "deduplicated backups"),
            ("rsnapshot", "snapshots with rsync"),
            ("duplicity", "encrypted backups to the cloud"),
            ("zstd", "fast compression"),
            ("pigz", "gzip on all cores"),
        ],
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    pub category: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// Present on the server, by whatever means: the apt package, or the program itself
    /// (Docker from its maker's repository is `docker-ce`, not the `docker.io` of the list).
    pub installed: bool,
    /// The apt package of this name is installed, so apt can remove it.
    pub managed: bool,
    /// The maker whose repository it comes from, when not the distribution.
    pub source: Option<&'static str>,
    /// How a program that is there, but not as the apt package of this name, was installed.
    pub method: Method,
}

/// How a program got onto the server, and so how it can be taken off again.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "what", rename_all = "lowercase")]
pub enum Method {
    /// Nothing is known, or the program is not there.
    #[default]
    None,
    /// An apt package of another name (`docker-ce` for the `docker.io` of the list).
    Apt(String),
    Snap(String),
    /// Files put there by hand, under /usr/local.
    Files(Vec<String>),
    /// Somewhere else: shown, never touched.
    Other(String),
}

impl Method {
    /// HostTuner can take it off by this way.
    pub fn removable(&self) -> bool {
        matches!(self, Method::Apt(_) | Method::Snap(_) | Method::Files(_))
    }
    pub fn label(&self) -> String {
        match self {
            Method::None => String::new(),
            Method::Apt(p) => format!("apt: {p}"),
            Method::Snap(n) => format!("snap: {n}"),
            Method::Files(f) => format!("file: {}", f.first().map_or("", String::as_str)),
            Method::Other(p) => p.clone(),
        }
    }
}

/// `apt-cache policy` output: package to whether it is installed. Packages the system does
/// not offer have no candidate and are left out.
pub fn parse_policy(text: &str) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    let mut name = "";
    let mut installed = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            name = line.strip_suffix(':').unwrap_or("");
        } else if let Some(v) = line.trim().strip_prefix("Installed: ") {
            installed = v != "(none)";
        } else if let Some(v) = line.trim().strip_prefix("Candidate: ")
            && (installed || v != "(none)")
        {
            out.insert(name.to_owned(), installed);
        }
    }
    out
}

fn entries(
    known: &BTreeMap<String, bool>,
    release: &str,
    makers: &[&'static Vendor],
    snap: bool,
) -> Vec<Entry> {
    let mut seen = BTreeSet::new();
    let mut list = Vec::new();
    // Vendor packages first, so that they win over an old copy in the distribution.
    for vendor in makers.iter().filter(|v| v.codenames.contains(&release)) {
        for (name, about) in vendor.packages {
            seen.insert(*name);
            list.push(Entry {
                category: if vendor.id.starts_with("custom-") {
                    CUSTOM
                } else {
                    CLOUDS
                },
                name,
                about,
                installed: known.get(*name).copied().unwrap_or(false),
                managed: known.get(*name).copied().unwrap_or(false),
                source: Some(vendor.name),
                method: Method::None,
            });
        }
    }
    for (name, package, about, program) in SNAPS {
        if snap && !known.contains_key(*package) {
            list.push(Entry {
                category: CLOUDS,
                name,
                about,
                installed: Path::new(program).exists(),
                managed: Path::new(program).exists(),
                source: Some("snap"),
                method: Method::None,
            });
        }
    }
    for (category, packages) in CATALOG {
        for (name, about) in *packages {
            if let Some(installed) = known.get(*name)
                && seen.insert(name)
            {
                list.push(Entry {
                    category,
                    name,
                    about,
                    installed: *installed,
                    managed: *installed,
                    source: None,
                    method: Method::None,
                });
            }
        }
    }
    // Keep each category together, in the order of the catalogue.
    list.sort_by_key(|e| {
        CATALOG
            .iter()
            .position(|c| c.0 == e.category)
            .unwrap_or(usize::MAX)
    });
    list
}

/// The catalogue as this system offers it.
pub fn catalog() -> Result<Vec<Entry>> {
    let (makers, broken) = vendors();
    if let Some(error) = broken {
        anyhow::bail!("{CUSTOM_FILE}: {error}");
    }
    let out = Command::new("apt-cache")
        .arg("policy")
        .args(CATALOG.iter().flat_map(|c| c.1.iter().map(|p| p.0)))
        .args(makers.iter().flat_map(|v| v.packages.iter().map(|p| p.0)))
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .context("apt-cache is not available; this works on Debian and Ubuntu")?;
    let mut list = entries(
        &parse_policy(&String::from_utf8_lossy(&out.stdout)),
        &codename(),
        makers,
        Path::new("/usr/bin/snap").exists(),
    );
    // Installed some other way than the package of this name: from a maker's repository,
    // by hand, from a snap. It counts as there, and HostTuner neither installs a second copy
    // on top of it nor removes it.
    for entry in &mut list {
        if !entry.installed && is_present(entry.name) {
            entry.installed = true;
        }
    }
    // `dpkg -S` for each one found: side by side.
    std::thread::scope(|scope| {
        for entry in list.iter_mut().filter(|e| e.installed && !e.managed) {
            scope.spawn(move || entry.method = method_of(entry.name));
        }
    });
    Ok(list)
}

/// The programs a catalogue name stands for, where they differ from the package name.
fn programs_of(name: &str) -> Vec<&str> {
    match name {
        "docker.io" => vec!["docker"],
        "docker-compose-v2" => vec!["docker-compose"],
        "ripgrep" => vec!["rg"],
        "fd-find" => vec!["fdfind", "fd"],
        "bat" => vec!["batcat", "bat"],
        "bind9-dnsutils" => vec!["dig"],
        "mtr-tiny" => vec!["mtr"],
        "iproute2" => vec!["ip"],
        "net-tools" => vec!["netstat"],
        "postgresql-client" => vec!["psql"],
        "redis-tools" => vec!["redis-cli"],
        "mariadb-client" => vec!["mysql", "mariadb"],
        "python3-pip" => vec!["pip3", "pip"],
        "build-essential" => vec!["make", "gcc"],
        "sysstat" => vec!["iostat"],
        "unattended-upgrades" => vec!["unattended-upgrade"],
        "awscli" | "aws-cli" => vec!["aws"],
        "azure-cli" => vec!["az"],
        "google-cloud-cli" => vec!["gcloud"],
        "apparmor-utils" => vec!["aa-status"],
        "nfs-common" => vec!["showmount"],
        "cifs-utils" => vec!["mount.cifs"],
        "pciutils" => vec!["lspci"],
        "usbutils" => vec!["lsusb"],
        "smartmontools" => vec!["smartctl"],
        "nvme-cli" => vec!["nvme"],
        "acl" => vec!["getfacl"],
        "mdadm" => vec!["mdadm"],
        "lvm2" => vec!["lvs"],
        "borgbackup" => vec!["borg"],
        "chrony" => vec!["chronyd"],
        "etckeeper" => vec!["etckeeper"],
        "auditd" => vec!["auditctl"],
        "python3-venv" | "zip" | "unzip" => vec![],
        other => vec![other],
    }
}

fn on_path(program: &str) -> bool {
    [
        "/usr/local/sbin",
        "/usr/local/bin",
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/bin",
        "/snap/bin",
    ]
    .iter()
    .any(|d| Path::new(d).join(program).is_file())
}

/// Docker's compose is a plugin of `docker`, not a program of its own, from either source.
fn compose_plugin() -> bool {
    [
        "/usr/libexec/docker/cli-plugins/docker-compose",
        "/usr/lib/docker/cli-plugins/docker-compose",
        "/usr/local/lib/docker/cli-plugins/docker-compose",
    ]
    .iter()
    .any(|p| Path::new(p).is_file())
}

const PROGRAM_DIRS: [&str; 7] = [
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
    "/snap/bin",
];

/// Where the program of this catalogue name is, as the shell would find it.
fn locate(name: &str) -> Option<PathBuf> {
    if name == "docker-compose-v2" {
        for p in [
            "/usr/libexec/docker/cli-plugins/docker-compose",
            "/usr/lib/docker/cli-plugins/docker-compose",
            "/usr/local/lib/docker/cli-plugins/docker-compose",
        ] {
            if Path::new(p).is_file() {
                return Some(p.into());
            }
        }
    }
    programs_of(name)
        .iter()
        .flat_map(|p| PROGRAM_DIRS.iter().map(move |d| Path::new(d).join(p)))
        .find(|p| p.is_file())
}

/// `dpkg -S` line: `docker-ce-cli: /usr/bin/docker`, or several packages before the colon.
pub fn parse_dpkg_owner(text: &str) -> Option<String> {
    let line = text.lines().next()?;
    let (packages, path) = line.split_once(": ")?;
    if !path.starts_with('/') {
        return None;
    }
    let first = packages.split(',').next()?.trim();
    let package = first.split(':').next()?;
    (!package.is_empty()
        && package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)))
    .then(|| package.to_owned())
}

/// Directories under /usr/local that belong to everybody; never taken as a program's own.
const SHARED_LOCAL: [&str; 11] = [
    "bin", "sbin", "lib", "lib64", "share", "etc", "include", "src", "games", "man", "libexec",
];

/// The files a hand-made install of this program consists of: the file in /usr/local/bin, and
/// the folder it points into when that is a folder of its own (`/usr/local/aws-cli`).
pub fn local_files(path: &Path) -> Option<Vec<String>> {
    let rest = path.strip_prefix("/usr/local/").ok()?;
    let mut parts = rest.components();
    let dir = parts.next()?.as_os_str().to_str()?;
    if !["bin", "sbin"].contains(&dir) || parts.count() != 1 {
        return None;
    }
    let mut files = vec![path.to_string_lossy().into_owned()];
    if let Ok(real) = std::fs::canonicalize(path)
        && let Ok(inside) = real.strip_prefix("/usr/local/")
        && let Some(top) = inside
            .components()
            .next()
            .and_then(|c| c.as_os_str().to_str())
        && !SHARED_LOCAL.contains(&top)
        && Path::new("/usr/local").join(top).is_dir()
    {
        files.push(format!("/usr/local/{top}"));
    }
    Some(files)
}

/// Finds out how a program that is on the server but not as the package of its name got there.
pub fn method_of(name: &str) -> Method {
    let Some(path) = locate(name) else {
        return Method::None;
    };
    if path.starts_with("/snap/bin") {
        return if is_snap(name) {
            Method::Snap(name.to_owned())
        } else {
            Method::Other(format!("snap: {}", path.display()))
        };
    }
    for candidate in [std::fs::canonicalize(&path).ok(), Some(path.clone())]
        .into_iter()
        .flatten()
    {
        let owner = Command::new("dpkg")
            .arg("-S")
            .arg(&candidate)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| parse_dpkg_owner(&String::from_utf8_lossy(&o.stdout)));
        if let Some(package) = owner {
            return Method::Apt(package);
        }
    }
    match local_files(&path) {
        Some(files) => Method::Files(files),
        None => Method::Other(path.to_string_lossy().into_owned()),
    }
}

pub fn is_present(name: &str) -> bool {
    if name == "docker-compose-v2" && compose_plugin() {
        return true;
    }
    programs_of(name).iter().any(|p| on_path(p))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_owner_of_a_file_is_read_from_dpkg() {
        use super::parse_dpkg_owner as owner;
        assert_eq!(
            owner("docker-ce-cli: /usr/bin/docker\n").as_deref(),
            Some("docker-ce-cli")
        );
        assert_eq!(
            owner("libc6:amd64: /lib/x86_64-linux-gnu/libc.so.6").as_deref(),
            Some("libc6")
        );
        assert_eq!(owner("a, b: /usr/bin/x").as_deref(), Some("a"));
        assert_eq!(owner("dpkg-query: no path found matching pattern"), None);
        assert_eq!(owner(""), None);
    }

    #[test]
    fn only_a_file_of_usr_local_bin_is_taken_for_a_hand_made_install() {
        use super::local_files as files;
        use std::path::Path;
        assert_eq!(files(Path::new("/usr/bin/helm")), None);
        assert_eq!(files(Path::new("/usr/local/lib/x")), None);
        assert_eq!(files(Path::new("/usr/local/bin/a/b")), None);
        assert_eq!(
            files(Path::new("/usr/local/bin/nonexistent-tool")),
            Some(vec!["/usr/local/bin/nonexistent-tool".to_owned()])
        );
    }

    #[test]
    fn a_program_is_looked_for_by_its_own_name_where_it_differs_from_the_package() {
        assert_eq!(programs_of("docker.io"), ["docker"]);
        assert_eq!(programs_of("ripgrep"), ["rg"]);
        assert_eq!(programs_of("htop"), ["htop"]);
        assert!(programs_of("zip").is_empty());
        // Something that certainly is not there.
        assert!(!is_present("definitely-not-a-program-xyz"));
        // `sh` is on every system this runs on.
        assert!(on_path("sh"));
    }

    use super::*;

    #[test]
    fn policy_output_marks_installed_and_drops_unknown_packages() {
        let text = "mc:\n  Installed: (none)\n  Candidate: 3:4.8\n  Version table:\nnano:\n  Installed: 7.2\n  Candidate: 7.2\nbtop:\n  Installed: (none)\n  Candidate: (none)\n";
        let known = parse_policy(text);
        assert_eq!(known.get("mc"), Some(&false));
        assert_eq!(known.get("nano"), Some(&true));
        assert!(!known.contains_key("btop"));
        let list = entries(&known, "unknown", &[], false);
        assert_eq!(list.len(), 2);
        assert!(list[1].installed && list[1].name == "nano");
    }

    #[test]
    fn vendor_repositories_are_pinned_and_only_offered_where_published() {
        let builtin: Vec<&'static Vendor> = VENDORS.iter().collect();
        let noble = entries(&BTreeMap::new(), "noble", &builtin, true);
        assert!(
            noble
                .iter()
                .any(|e| e.name == "aws-cli" && e.source == Some("snap"))
        );
        assert!(
            noble
                .iter()
                .any(|e| e.name == "terraform" && e.source == Some("HashiCorp"))
        );
        assert!(noble.iter().any(|e| e.name == "azure-cli"));
        let known = [
            ("azure-cli".to_owned(), false),
            ("awscli".to_owned(), false),
        ]
        .into();
        let trixie = entries(&known, "trixie", &builtin, true);
        assert!(
            !trixie.iter().any(|e| e.name == "aws-cli"),
            "Debian has awscli"
        );
        let azure = trixie.iter().find(|e| e.name == "azure-cli").unwrap();
        assert_eq!(azure.source, None, "Debian carries it itself");

        let root = tempfile::tempdir().unwrap();
        let names = vec!["terraform".to_owned(), "mc".to_owned()];
        assert_eq!(needed_in(root.path(), "noble", &names).len(), 1);
        let [(list, source), (_, pin)] = repository_files(&VENDORS[0], "noble", true);
        assert!(source.contains("signed-by=/etc/apt/keyrings/tunewright-hashicorp.asc"));
        assert!(source.ends_with("https://apt.releases.hashicorp.com noble main\n"));
        assert!(
            pin.starts_with(
                "Package: *\nPin: origin apt.releases.hashicorp.com\nPin-Priority: 1\n"
            )
        );
        let list = root.path().join(list);
        fs::create_dir_all(list.parent().unwrap()).unwrap();
        fs::write(&list, source).unwrap();
        assert!(needed_in(root.path(), "noble", &names).is_empty());
    }

    #[test]
    fn own_repositories_are_checked_before_use() {
        let good = "[[repo]]\nname = \"PostgreSQL\"\nkey_url = \"https://www.postgresql.org/media/keys/ACCC4CF8.asc\"\nurl = \"https://apt.postgresql.org/pub/repos/apt\"\nsource = \"{codename}-pgdg main\"\ncodenames = [\"noble\"]\npackages = { \"postgresql-17\" = \"PostgreSQL 17\" }\n";
        let repos = parse_custom(good).unwrap();
        assert_eq!(repos[0].id, "custom-postgresql");
        let makers: Vec<&'static Vendor> = Vec::leak(repos).iter().collect();
        let list = entries(&BTreeMap::new(), "noble", &makers, false);
        assert_eq!((list[0].category, list[0].name), (CUSTOM, "postgresql-17"));
        for bad in [
            good.replace("https://apt.", "http://apt."),
            good.replace(
                "apt.postgresql.org/pub/repos/apt",
                "archive.ubuntu.com/ubuntu",
            ),
            good.replace("{codename}-pgdg main", "x\\ndeb evil"),
            good.replace("\"postgresql-17\" =", "\"--purge\" ="),
        ] {
            assert!(parse_custom(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_catalogue_name_is_a_valid_package_listed_once() {
        let mut names: Vec<&str> = CATALOG
            .iter()
            .flat_map(|c| c.1.iter().map(|p| p.0))
            .collect();
        assert!(
            VENDORS
                .iter()
                .flat_map(|v| v.packages)
                .all(|p| crate::updates::valid_name(p.0))
        );
        // azure-cli is in both on purpose.
        names.extend(VENDORS.iter().flat_map(|v| v.packages.iter().map(|p| p.0)));
        names.retain(|n| *n != "azure-cli");
        let unique: std::collections::BTreeSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len());
        assert!(names.iter().all(|n| crate::updates::valid_name(n)));
    }
}
