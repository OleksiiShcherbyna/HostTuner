# Tunewright (`tw`)

Tunewright checks, secures, maintains and carefully tunes Ubuntu 24.04 and Debian 13 servers (x86-64, and aarch64 for Multipass on Apple Silicon). Use it on the server itself (`sudo tw`: commands and a full-screen program) or from your own computer through `twc`, a window for macOS and Linux that works over SSH.

- **Check**: diagnostics, live graphs, the journal, what has failed, a report in HTML or PDF.
- **Security**: an audit with one-at-a-time fixes, a selection of CIS recommendations, security updates sorted by CVE, SSH keys and the firewall.
- **Maintain**: updates and programs, disk cleanup and the folder tree, log rotation, nightly backups, services and containers.
- **Tune**: profiles (web, low-latency, database, file server, Ethereum node), repeated benchmarks with before/after charts, a guided wizard, a careful custom-kernel workflow.

A change shows what it will do first and asks you to type a word. Settings changes can be rolled back; removing packages and deleting data cannot.

## Screenshots

### In the terminal: `sudo tw`

| | |
|---|---|
| ![Updates offered after the check](docs/screenshots/01-updates-offer.svg) | ![Picking packages](docs/screenshots/02-updates.svg) |
| ![Start screen](docs/screenshots/03-start.svg) | ![Problems with explanations](docs/screenshots/04-problems.svg) |
| ![Typed confirmation](docs/screenshots/05-confirm.svg) | ![History of changes](docs/screenshots/06-history.svg) |
| ![Diagnosis](docs/screenshots/07-diagnosis.svg) | ![Plan](docs/screenshots/08-plan.svg) |
| ![Charts](docs/screenshots/09-charts.svg) | ![Key list](docs/screenshots/10-keys.svg) |
| ![Installing programs](docs/screenshots/11-programs.svg) | |

## Install

Download from **Releases**:

| You want | File |
|---|---|
| `tw` on a server, Intel or AMD | `Tunewright-*-server-linux-x86_64` |
| `tw` on a server, ARM | `Tunewright-*-server-linux-aarch64` |
| The window on a Linux desktop (x86-64) | `Tunewright-*-window-linux-x86_64.tar.gz` |
| The window on a Mac (Apple Silicon) | `Tunewright-*-window-macos-arm64.dmg`, when the release has one |

On a server:

```sh
sha256sum -c --ignore-missing SHA256SUMS   # must print: OK
sudo install -m 0755 Tunewright-*-server-linux-$(uname -m) /usr/local/bin/tw
sudo tw
```

The binary is static: no Rust, no libraries. A SHA256 sum shows the file was not damaged; it does not prove who made it.

## The window: `twc`

It manages one or several servers over your own `ssh`. Nothing has to be installed on them: `tw` is copied there for the duration of a task. Passwords are kept in memory; if you tick "Remember", also in the system keychain (on Linux through `secret-tool`).

- **Linux**: unpack the archive and run `./twc` from that folder. Needs Ubuntu 24.04, Debian 13 or newer and a desktop with Vulkan. Build it yourself with `packaging/linux/build.sh`.
- **Mac**: open the disk image, or build with `packaging/macos/build-app.sh`. The build is not signed by Apple; if macOS refuses to open it, run `xattr -dr com.apple.quarantine /Applications/Tunewright.app` once. The Mac copy updates itself.

| Group | Tabs |
|---|---|
| State | overview with a list of what to do, diagnosis and network tools, live graphs, journal, history with rollback, report (HTML or PDF) |
| Security | fixes with automatic undo and CIS recommendations, accounts, SSH keys and firewall, updates with their CVEs |
| Maintenance | disk cleanup, folder tree and log rotation, backups, services, containers by application, programs |
| Tuning | templates with a before/after measurement, kernel checks |

Also: server groups, a summary of all servers and watched websites, background checks with notifications, a command palette (⌘K or Ctrl+K). The interface is in Russian and English. More in [docs/client.md](docs/client.md) (in Russian).

## In the terminal

`sudo tw` opens the full-screen program. Without `sudo` it only looks.

| Key | What it does |
|---|---|
| `Enter`, `m`, `a` | prepare the plan, measure, apply |
| `f` | problems found, what each fix changes and its risk |
| `U` / `P` / `S` | updates, programs, services to restart |
| `D` / `X` | what is slow now, what has failed |
| `B` / `V` | CIS check, security updates by CVE |
| `C` / `T` / `L` | disk cleanup, folder tree, large logs |
| `K` | backups |
| `N` | people: switch an account off or on, sudo |
| `H` / `w` | history with rollback, report |
| `?` | all keys |

The most used commands:

```sh
tw scan                       # what this server is
tw audit                      # security audit, read-only
tw diagnose                   # what is the bottleneck right now
tw health                     # failed services and containers
tw updates cve                # security updates by CVE, attacked ones first
sudo tw compliance            # CIS recommendations; --fix ID, --undo ID
sudo tw disk --json           # what can be cleaned; then sudo tw clean ...
sudo tw backup setup --path /etc --path /srv
sudo tw history               # what was changed and how to undo it
tw report --full -o report.html
```

All commands, the profiles, measurements, security fixes, the custom kernel and how it is tested: **[docs/guide.md](docs/guide.md)**.

## What can and cannot be undone

- Profile settings, security fixes and CIS fixes are recorded and can be rolled back. Network and SSH changes roll back by themselves unless you confirm from a new session.
- A package upgrade, a removal, disk cleanup and deleted files cannot be rolled back.
- Backups stay on the same server: they do not protect against losing its disk.
- The server is never rebooted.

## Trying it on a Mac with Multipass

Tunewright tunes Linux, so on a Mac it runs inside a Multipass Ubuntu VM; there is no macOS binary. On a Linux machine run `tests/release.sh` (it builds `x86_64` and `aarch64` static files and one `SHA256SUMS`). Copy `dist/` to the Mac and run `tests/multipass.sh` (read-only checks) or `tests/multipass.sh apply` (also measures, applies and rolls back inside the VM). The script deletes its VM when it ends and never touches the Mac.

## Limits

- Ubuntu 24.04 and Debian 13 only. x86-64 is tested in QEMU guests. aarch64 was checked on Ubuntu 24.04 in Multipass on Apple Silicon, not on Debian. Other systems get diagnostics, not changes.
- Tunewright is tested in QEMU virtual machines. A virtual machine does not show real CPU governor, IRQ, disk controller or network behaviour. Charts from a VM prove the program works, not that your hardware gets faster. The program says so when it detects a hypervisor.
- A measurement error, a timeout or a different target means "unconfirmed"; the program then recommends a rollback.
- Settings that need evidence (swap pressure, NVMe, a running database or file service, bare metal) stay off without it.
- Reboot-dependent settings need separate consent; Tunewright never reboots the server.
- Ethereum nodes: Tunewright never reads, copies or prints keys, keystores or passwords and never starts, stops or restarts clients or validators. Testnet is the default; mainnet needs a separate typed confirmation.
- The auto-rollback timer protects network and SSH changes. It cannot help when the server hangs or the machine is unreachable at the network level.
- Updates, services, history, the daily check, cleanup, log rotation, CIS fixes, backups and deleting have unit tests only. Try them in a VM first.
- Not covered yet: other bootloaders than GRUB and non-Debian-family systems.

