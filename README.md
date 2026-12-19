<div align="center">

<img src="docs/images/logo.png" width="112" alt="HostTuner">

# HostTuner

<sub>formerly Tunewright</sub>

**Check, secure, maintain and tune Ubuntu and Debian servers.**<br>
One static binary with a terminal UI, and a desktop window that manages your servers over SSH.

[![Release](https://img.shields.io/github/v/release/OleksiiShcherbyna/HostTuner?label=release&color=4c8bf5)](https://github.com/OleksiiShcherbyna/HostTuner/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-2024-orange?logo=rust)
![Servers](https://img.shields.io/badge/servers-Ubuntu%2024.04%20%7C%2026.04%20%7C%20Debian%2013-E95420?logo=ubuntu&logoColor=white)
![Window](https://img.shields.io/badge/window-macOS%20%7C%20Linux%20%7C%20Windows-555?logo=linux&logoColor=white)

[Install](#install) · [The window](#the-window-htc) · [The terminal](#the-terminal-sudo-ht) · [Safety](#safety) · [Built with](#built-with) · [Reference](docs/guide.md) · [Compared with others](docs/competitors.md) (Russian) · [What to improve](docs/improvements.md) (Russian)

<img src="docs/screenshots/demo.gif" width="860" alt="Check the server, read what each fix would change, see the typed confirmation">

</div>

## Why

A server collects trouble quietly: password logins left open, updates waiting, a disk filling with logs, a service that died last week. HostTuner finds it, says in plain words what each thing means, and fixes it one step at a time: **you see what will change, and nothing happens until you type a word.**

### Advantages

| | |
|---|---|
| **Light** | **No agent, no daemon, no open port.** Nothing sits in the server's memory. The window copies one static `ht` over your own `ssh`, runs it and leaves. Watching while the window is closed (history, alerts) is a systemd timer that starts a read-only check for a few seconds and exits. |
| **Fast** | One small static binary (no runtime, no libraries) starts at once; a copy stays on the server, so the next task begins without uploading. The window shows the last data immediately, draws its own graphs and diagram, and opens all the tabs of a server in one pass. |
| **Safe** | Every change shows what it will do and waits for a typed word; security fixes can be rolled back, and network and SSH changes undo themselves unless you confirm from a new session. Secrets stay out of the process list and are kept in files only root can read. The timers run in a systemd sandbox (see below). |
| **Convenient** | One window for many servers: folders, side-by-side comparison, rolling updates that stop on the first failure, a command palette (`⌘K`), English and Russian, and the same work in a terminal (`sudo ht`) on a server with no screen. |
| **Simple** | Every tab says what it is for, risks are explained in plain words, and the first start is: add a server, compare the key, read the overview. No configuration file to write. |

### How HostTuner protects your server

- Connections use your system OpenSSH and your `~/.ssh/config`; host keys are checked and shown for you to compare. No password is ever put on a command line.
- The copy of `ht` on the server lives where only root can write, and a timer refuses to run a file someone else could replace.
- The Telegram token goes to `curl` on its standard input (never into the process list) and rests in `/etc/hosttuner/notify.toml`, mode 600, root only. Addresses and tokens are checked for unexpected characters before use.
- The timers' services run with `NoNewPrivileges`, a read-only file system but for `/var/lib/hosttuner`, read-only home folders, and no access to kernel settings or modules. When alerts go by e-mail the mail program needs more, so that service gets the lighter sandbox.
- Only files with our own mark are ever changed or removed; everything else on the server is left alone. Removing the alerts or the history deletes the timer and its unit files.

## On main, not released yet

- **Clearer confirmations:** the word to type is a small button that fills the box; a fix that is already in effect shows a green "already on"; reasons for a refused fix are in the window's language.
- **Dependencies and audit:** ratatui 0.30 (`cargo audit` is clean), every `unsafe` call to the C library is in one module or has a `SAFETY` comment.
- **Steadier connections, clearer choice:** a connection cut by the server while it starts (ssh `kex_exchange_identification`, a dead shared connection) is retried instead of shown as an error; the chosen server and tab have an outline; spacing is tighter.
- **Reached through another server:** a "through a server first" field in the server form (`user@host:port`, ssh `-J`). The jump server is reached by key or agent only; a password goes to the target server and nothing else.
- **More ways to be told, and when not to:** a chat webhook (Slack, Discord, Mattermost) and ntfy beside Telegram and e-mail, quiet hours (findings are held and told afterwards), and an alert when the newest backup is older than N days.
- **Events beside the graphs:** what the alerts noticed (a problem, back to normal, an SSH login, a new key) is kept for eight days and listed under the history graphs.
- **The Overview score** (0 to 100) beside each server in the list, and a Russian/English switch, a password strength bar and a Caps Lock note on the sign-in screen; wrong tries are counted on disk.
- **Import from PuTTY** sessions together with `~/.ssh/config`.
- **Drift:** a baseline of users, SSH keys, ports, boot services, key files (sshd, sudoers, cron, PAM, by checksum) and set-uid programs, and what changed since, in plain words.

## New in 0.3.14

- **A settings window** that opens over the middle of the program, without a search box: language and start-up (open the last server, tab names), appearance, monitoring (how often to read, whether the dots move), connection (how long to wait, how often to check the link), notifications, the server program, updates and about.
- **The timers run in a sandbox** (no new privileges, a read-only file system but for `/var/lib/hosttuner`, no kernel settings), and the history and alerts timers were run on a real systemd as root in a disposable VM (`cargo xtask vm ubuntu-24.04 watch`).
- **Smoother:** folders slide open, tab names fade in with the rail. **Mac:** the release builds the `.dmg` and lists its checksum, so "Update" in the program can install it.

## New in 0.3.13

- **Network diagram you can move:** the internet, interfaces, server, Docker networks and containers as an animated block diagram with traffic on the lines. Wheel to zoom, drag the background, drag blocks to rearrange them; a click opens a window with the image, addresses (click to copy), ports, Compose project, what it is joined to and its graph, while related containers stay lit and the rest fades.
- **Graphs drawn with their figures in place**, and a server list in one style (equal icon buttons, folders, one row of small status pills).

The window needs the newest `ht` on the server for the container details; it copies it there by itself.

## New in 0.3.12

- **Redesign:** a rail of one-colour tab icons at the left, the open tab a solid accent block; thin large page titles; contour pill buttons; flat cards; ring gauges; a neutral graphite **HostTuner** theme with soft pastel colours (choose it in Settings → Appearance).
- **History for days:** a timer on the server keeps a light reading a minute for eight days; the Monitoring tab draws 6 hours, a day or a week.
- **Security:** automatic security updates in one button · vulnerability scan of container images (Trivy, run as a container) · alerts for a new user, SSH key or listening port.
- **Several servers:** rolling update one by one that stops on the first failure · deeper comparison of two servers.
- **Network diagram:** the internet, interfaces, server, Docker networks and containers as an animated block diagram with traffic on the lines; click a block for its graph.
- **VPN:** your own WireGuard server in one button, devices with QR codes.
- **Disk health:** SMART of every disk with plain-word warnings.
- **SSH tunnels:** local, reverse and SOCKS forwarding per server, from the Access tab.
- **Hardware:** temperatures, fans, video cards and the load of every container, on the Monitoring tab.
- **Also:** follow mode for logs · PostgreSQL and MySQL/MariaDB card · Windows keeps remembered passwords in the Credential Manager.

Details of every release: [CHANGELOG.md](CHANGELOG.md).

## What it does

| | |
|---|---|
| **Check** | diagnostics of CPU, memory, disk and network · live graphs and an animated network diagram by interface and container, plus a day and week of history kept by a timer on the server · the system journal and a follow mode · PostgreSQL and MySQL/MariaDB status and sizes · failed services and containers · a report in HTML or PDF |
| **Files** | a file browser for the server: folders, viewing, upload, download, move, copy, delete, permissions and owner; system files are shown only |
| **Secure** | audit with one-at-a-time fixes and automatic undo · a selection of 89 CIS recommendations (read-only, a few with a fix and undo) · security updates sorted by CVE, attacked ones first · automatic security updates in one button · vulnerabilities of container images (Trivy) · fail2ban · alerts for a new user, SSH key or open port · SSH keys, firewall, login attempts |
| **Maintain** | package updates · install and remove programs · disk cleanup and "what ate the disk" · log rotation · nightly backups · services · containers grouped by application |
| **People** | users and groups · new users with an SSH key · switching an account off · folder permissions |
| **Tune** | profiles for web, low latency, database, file server, Ethereum node · repeated benchmarks with before/after charts · rollback · a careful custom-kernel workflow |
| **Many servers** | groups · one summary for all · side-by-side comparison of two servers · rolling updates one server at a time that stop on failure · watched websites and certificates · background checks with notifications |

## Install

Take a file from **[Releases](https://github.com/OleksiiShcherbyna/HostTuner/releases/latest)**:

| You want | File |
|---|---|
| `ht` on a server, Intel or AMD | `HostTuner-*-linux-TUI-x86_64` |
| `ht` on a server, ARM | `HostTuner-*-linux-TUI-aarch64` |
| The window on a Linux desktop (x86-64) | `HostTuner-*-linux-GUI-x86_64.tar.gz` |
| The window on Windows 10 or 11 (x86-64) | `HostTuner-*-windows-GUI-x86_64.zip` |
| The window on a Mac (Apple Silicon) | `HostTuner-*-macos-GUI-arm64.dmg`, when the release has one |

**On a server:**

```sh
sha256sum -c --ignore-missing SHA256SUMS      # must print: OK
gh attestation verify HostTuner-*-linux-TUI-$(uname -m) --repo OleksiiShcherbyna/HostTuner   # where it was built (releases after 0.3.14)
sudo install -m 0755 HostTuner-*-linux-TUI-$(uname -m) /usr/local/bin/ht
sudo ht
```

**On Linux desktop:** unpack the archive and run `./htc` from that folder (Ubuntu 24.04, Debian 13 or newer, Vulkan).

**On a Mac:** open the disk image, or build it yourself (Rust from rustup, Xcode):

```sh
git clone https://github.com/OleksiiShcherbyna/HostTuner.git && cd HostTuner
cargo xtask mac && open dist/HostTuner.app
```

To build, replace the installed app and start it in one go: `cargo xtask install-mac` (it also removes an old `Tunewright.app`). The build script builds the app (`dist/HostTuner.app`) and the disk image `dist/HostTuner-<version>-macos-GUI-<arm64|x86_64>.dmg` in one go; the first run takes a while.

The Mac build is not signed by Apple. If macOS refuses to open a downloaded copy: `xattr -dr com.apple.quarantine /Applications/HostTuner.app`.

## The window: `htc`

<div align="center">
<img src="docs/screenshots/window-overview.png" width="860" alt="Overview: the score, what to do first and what to fix">
</div>

| Live graphs, figures on the grid lines | Network diagram: move, zoom, click |
|---|---|
| ![Monitoring](docs/screenshots/window-monitor.png) | ![Network diagram with a container window](docs/screenshots/window-network.png) |
| **Security fixes, each with its risk** | |
| ![Security fixes](docs/screenshots/window-security.png) | |

<sub>The Linux window with a throwaway demo server in a container. The containers in the diagram are made up for the picture.</sub>

**Start in a minute:**

1. Press **+ Add**: address, user, and a password or an SSH key.
2. Compare the server's key fingerprint and accept it.
3. **Overview** shows what to do first; click an item to go there.
4. Every change shows what it will do and asks you to type a word.

The look follows one system: a rail of one-colour tab icons at the left with a solid accent block on the open tab, thin large page titles, hair-thin borders, ring gauges, icon buttons with tooltips on the top bar. `⌘K` (`Ctrl+K`) opens a command palette. The interface is in English and Russian. Passwords are kept in memory; if you tick "Remember", also in the system keychain. More in [docs/client.md](docs/client.md) (in Russian).

## The terminal: `sudo ht`

The same work on the server itself. Without `sudo` it only looks.

| Key | What it does | Key | What it does |
|---|---|---|---|
| `f` | problems and their fixes | `U` / `P` | updates, programs |
| `D` / `X` | what is slow, what has failed | `S` / `N` | services, people |
| `B` / `V` | CIS check, updates by CVE | `C` / `T` / `L` | cleanup, folders, logs |
| `K` / `F` | backups, files | `R` | schedule: timers and cron jobs |
| `H` / `w` | history and rollback, report | | |
| `Enter`, `m`, `a` | plan, measure, apply | `?` | all keys |

| After the check | What each fix would change |
|---|---|
| ![Updates offered after the check](docs/screenshots/tui-updates.png) | ![Problems with explanations](docs/screenshots/tui-problems.png) |
| **Every change asks for a typed word** | |
| ![Typed confirmation](docs/screenshots/tui-confirm.png) | |

**Commands**, for scripts and quick looks:

```sh
ht scan                       # what this server is
ht audit                      # security audit, read-only
ht diagnose                   # what is the bottleneck right now
ht health                     # failed services and containers
ht updates cve                # security updates by CVE, attacked ones first
sudo ht compliance            # CIS recommendations; --fix ID, --undo ID
sudo ht service list          # all services; start, stop, restart, enable, log
sudo ht account list          # people; add, key, group, lock, perms
sudo ht backup setup --path /etc --path /srv
sudo ht history               # what was changed and how to undo it
ht report --full -o report.html
sudo ht totp enable alice    # a code from an app after the key; undone in 5 minutes unless confirmed
ht netplan                    # the network settings of netplan, read only
```

All commands, profiles, measurements, fixes, the custom kernel and testing: **[docs/guide.md](docs/guide.md)**.

## Safety

- Profile settings, security fixes and CIS fixes are recorded and can be rolled back. Network and SSH changes roll back by themselves unless you confirm from a new session.
- A package upgrade, a removal, disk cleanup and deleted files cannot be rolled back.
- Backups stay on the same server: they do not protect against losing its disk.
- The server is never rebooted.

## Built with

| Part | Technology |
|---|---|
| Language | Rust (edition 2024), one Cargo workspace plus one for the window |
| Terminal UI | [ratatui](https://ratatui.rs) + [crossterm](https://github.com/crossterm-rs/crossterm) |
| Command line | [clap](https://github.com/clap-rs/clap), serde, TOML profiles |
| Window | [GPUI](https://www.gpui.rs) (the toolkit of the Zed editor) + [gpui-component](https://github.com/longbridge/gpui-component) |
| Connection | your system's OpenSSH; no server process, no open port |
| On the server | apt and dpkg, systemd, ufw, the Docker CLI; static musl binaries for x86-64 and ARM |
| Secrets | macOS Keychain, Windows Credential Manager or Secret Service; the window's own password as an Argon2id hash |
| Checks | unit tests, tests that change a real (disposable) system, QEMU end-to-end runs, GitHub Actions releases |

```
crates/engine      everything done on a server, and the terminal UI
crates/tw          the command line
crates/client      the window's logic: SSH, jobs, reports (no drawing)
crates/client-gui  the window itself
```

## Try it safely on a Mac

The window runs natively on a Mac, but `ht` tunes Linux, so to try it without a server it runs inside a Multipass Ubuntu VM; there is no macOS build of `ht`. On a Linux machine run `cargo xtask release` (it builds `x86_64` and `aarch64` static files and one `SHA256SUMS`). Copy `dist/` to the Mac and run `tests/multipass.sh` (read-only checks) or `tests/multipass.sh apply` (also measures, applies and rolls back inside the VM). The script deletes its VM when it ends and never touches the Mac.

## Limits

- Ubuntu 24.04, Ubuntu 26.04 and Debian 13. Ubuntu 26.04 LTS passes the same QEMU scenarios as 24.04 and Debian 13 in CI; Ubuntu 22.04 and Debian 12 are not supported: there you get diagnostics, not changes. x86-64 is tested in QEMU guests (Ubuntu 24.04, Ubuntu 26.04, Debian 13). aarch64 was checked on Ubuntu 24.04 in Multipass on Apple Silicon, not on Debian. Other systems get diagnostics, not changes.
- HostTuner is tested in QEMU virtual machines. A virtual machine does not show real CPU governor, IRQ, disk controller or network behaviour. Charts from a VM prove the program works, not that your hardware gets faster. The program says so when it detects a hypervisor.
- A measurement error, a timeout or a different target means "unconfirmed"; the program then recommends a rollback.
- Settings that need evidence (swap pressure, NVMe, a running database or file service, bare metal) stay off without it.
- Reboot-dependent settings need separate consent; HostTuner never reboots the server.
- Ethereum nodes: HostTuner never reads, copies or prints keys, keystores or passwords and never starts, stops or restarts clients or validators. Testnet is the default; mainnet needs a separate typed confirmation.
- The auto-rollback timer protects network and SSH changes. It cannot help when the server hangs or the machine is unreachable at the network level.
- Run on a real systemd in CI on Ubuntu 24.04, 26.04 and Debian 13: services (start, restart, stop, boot), files (make, copy, move, permissions, delete), backups (set up, archive, check), swap, CIS fixes with undo, cleanup of the package cache, log rotation, the update list, one package upgrade, people (add with a key, switch off and on, delete), drift (changed key files and new set-uid programs), and the second step for SSH (the key and a code from an app: a wrong or missing code is refused, the right one logs in, switching off puts every file back, and an unconfirmed change is undone by the systemd timer after five minutes). Upgrading everything at once and deleting backup archives have unit tests only: try them in a VM first. The history and alerts timers were also run on Ubuntu 24.04 in a VM.
- Not covered yet: other bootloaders than GRUB and non-Debian-family systems; hardware security keys (FIDO2) for SSH; changing netplan (it is read only); CrowdSec.

## Support the project

HostTuner is free and open source. If it saves you time, you can
[support its development on Patreon](https://patreon.com/Tunewright): it pays for new
features, testing on real servers and fixes.

## License

[MIT](LICENSE). Found a problem or have an idea? [Open an issue](https://github.com/OleksiiShcherbyna/HostTuner/issues).
