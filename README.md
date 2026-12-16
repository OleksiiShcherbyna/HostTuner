# Tunewright (`tw`)

Tunewright checks, secures, maintains and carefully tunes Ubuntu 24.04 and Debian 13 servers (x86-64, and aarch64 for Multipass on Apple Silicon). Use it on the server itself (`sudo tw`: commands and a full-screen program) or from your own computer through `twc`, a window for macOS and Linux that works over SSH.

- **Check**: diagnostics, live graphs, the journal, what has failed, a report in HTML or PDF.
- **Security**: an audit with one-at-a-time fixes, a selection of CIS recommendations, security updates sorted by CVE, SSH keys and the firewall.
- **Maintain**: updates and programs, disk cleanup and the folder tree, log rotation, nightly backups, services and containers.
- **Tune**: profiles (web, low-latency, database, file server, Ethereum node), repeated benchmarks with before/after charts, a guided wizard, a careful custom-kernel workflow.

A change shows what it will do first and asks you to type a word. Settings changes can be rolled back; removing packages and deleting data cannot.

## Screenshots

Taken by `tests/screenshots.py` in a throwaway Ubuntu 24.04 container.

| | |
|---|---|
| ![Updates offered after the check](docs/screenshots/01-updates-offer.svg) | ![Picking packages](docs/screenshots/02-updates.svg) |
| ![Start screen](docs/screenshots/03-start.svg) | ![Problems with explanations](docs/screenshots/04-problems.svg) |
| ![Typed confirmation](docs/screenshots/05-confirm.svg) | ![History of changes](docs/screenshots/06-history.svg) |
| ![Diagnosis](docs/screenshots/07-diagnosis.svg) | ![Plan](docs/screenshots/08-plan.svg) |
| ![Charts](docs/screenshots/09-charts.svg) | ![Key list](docs/screenshots/10-keys.svg) |
| ![Installing programs](docs/screenshots/11-programs.svg) | |

## Install (released binary)

Everything is on one page: **Releases** of this repository. Download for your platform: `tw-*-x86_64-linux-musl` or `tw-*-aarch64-linux-musl` for a server, `Tunewright-*-macos-arm64.dmg` for the Mac window, `Tunewright-*-linux-x86_64.tar.gz` for the Linux window. Then, for a server:

```sh
sha256sum -c --ignore-missing SHA256SUMS   # must print: OK
sudo install -m 0755 tw-*-$(uname -m)-linux-musl /usr/local/bin/tw
tw --version
```

The binary is static: no Rust, no libraries. A SHA256 sum proves the file was not damaged or changed after publishing; it does not prove who made it. Take both files from the same trusted place.

## Client for your own computer

`twc` is a native window for macOS (Apple Silicon) and Linux (x86-64), built on GPUI, the toolkit of the Zed editor. It manages one or several servers over your own SSH. Nothing has to be installed on them: `tw` is copied there for the duration of a task.

The tabs of a server, in four groups:

- **State**: overview with a list of what to do, diagnosis and network tools, live graphs, the journal, history with rollback, a report (HTML or PDF).
- **Security**: audit fixes with automatic undo, a selection of CIS recommendations with "Fix" and "Put back", accounts, SSH keys and the firewall, updates with the CVEs of the security ones (those already used in attacks first).
- **Maintenance**: disk cleanup, the folder tree, log rotation, nightly backups with a check and a restore, services and what has failed, containers grouped by application, programs.
- **Tuning**: templates with a before/after measurement, the kernel checks.

Also: a server tree with groups, a summary of all servers and watched websites, background checks with notifications, a command palette (⌘K or Ctrl+K). Every change asks you to type a word first.

**macOS.** Download `Tunewright-*-macos-arm64.dmg` from Releases when there is one, or build it: `packaging/macos/build-app.sh`. The build is not signed by Apple; if macOS refuses to open it, run `xattr -dr com.apple.quarantine /Applications/Tunewright.app` once. The Mac copy updates itself.

**Linux.** Unpack `Tunewright-*-linux-x86_64.tar.gz` and run `./twc` from that folder (Ubuntu 24.04, Debian 13 or newer, a graphical desktop with Vulkan), or build it: `packaging/linux/build.sh`.

More in [docs/client.md](docs/client.md) (in Russian).

## First commands (nothing changes yet)

```sh
tw scan                 # what this server is
tw audit                # security audit, read-only
tw plan low-latency     # what a profile would do and why, with risks
sudo tw                 # the guided wizard; it asks before every step
```

Nothing is changed until you type the word `APPLY` (or press `!` in the wizard). **Roll back** at any time with `sudo tw rollback latest`, or with the ID printed at apply time. Security fixes have their own undo: `sudo tw fix rollback ID`.

## Trying it on a Mac with Multipass

Tunewright tunes Linux, so on a Mac it runs inside a Multipass Ubuntu VM; there is no macOS binary. On a Linux machine run `tests/release.sh` (it builds `x86_64` and `aarch64` static files and one `SHA256SUMS`). Copy `dist/` to the Mac and run `tests/multipass.sh` (read-only checks) or `tests/multipass.sh apply` (also measures, applies and rolls back inside the VM). The script deletes its VM when it ends and never touches the Mac.

## The full-screen program

`sudo tw` opens it. Without `sudo` it only looks: nothing can change.

| Key | What it does |
|---|---|
| `Enter` | prepare the plan for the chosen task |
| `Tab` | next window; the arrows move only the focused one |
| `f` | problems found, what each fix changes and its risk; apply after typing `APPLY` |
| `U` | package updates: everything, ticked packages, or skip |
| `P` | install common tools (mc, btop, dig, mtr, docker and more): tick them, confirm with `INSTALL` |
| `S` | services still running old code after an upgrade, restart one at a time |
| `H` | everything Tunewright changed here, with rollback |
| `D` | what is slow right now, and advice about Docker containers |
| `w` | save the full report as HTML |
| `m`, `a` | measure; review and apply the plan |
| `C` / `T` / `L` | disk cleanup, folder tree (delete data), large logs and their rotation |
| `B` / `V` | CIS check with fixes that can be undone, security updates by CVE |
| `X` / `K` | failed services and containers, nightly backups |
| `v` | switch between the chart views |
| `?` | all keys |

Updates are also offered once after the first check. **A package upgrade cannot be rolled back**,
and packages can restart their own services (Docker, a database). Before upgrading, the package
list and `/etc` are saved to `/var/backups/tunewright/` (root only, five newest kept). Nothing is
removed and the server is never rebooted.

## Programs and your own repositories

`P` installs common tools. Terraform, Packer, Vault, `gcloud`, `az`, `kubectl` and Helm come from
their makers' official repositories, connected only after you confirm and pinned so that they
cannot replace the distribution's packages. On Ubuntu the AWS CLI is Amazon's official snap; on
Debian it is the `awscli` package.

To offer packages from another repository, describe it in `/etc/tunewright/repos.toml` (owned by
root, not writable by others):

```toml
[[repo]]
name = "PostgreSQL"
key_url = "https://www.postgresql.org/media/keys/ACCC4CF8.asc"
url = "https://apt.postgresql.org/pub/repos/apt"
source = "{codename}-pgdg main"
codenames = ["noble", "trixie"]
packages = { "postgresql-17" = "PostgreSQL 17 server" }
```

## Daily check and other commands

```sh
tw check                      # security problems, serious load problems and waiting updates
sudo tw schedule on           # run the check every day; `off` removes the timer
tw containers                 # health checks that cost CPU, missing memory limits, restart loops
sudo tw history               # what was changed and how to undo it
```

`tw check --notify` (used by the timer) sends a message only when something needs attention.
Set the destination in `/etc/tunewright/notify.toml`, owned by root with `chmod 600`:

```toml
telegram_token = "123456:your-bot-token"
telegram_chat = "123456789"
# email = "admin@example.org"   # needs a working sendmail
```

## Security audit and fixes

`tw audit` is read-only. It checks SSH settings, the firewall, automatic updates, pending security updates, file permissions, open ports and risky services. Where an automatic fix exists it prints the command.

```sh
tw fix list
tw fix preview ssh-password-off     # shows the exact file, effect and risk
sudo tw fix apply ssh-password-off  # asks APPLY, then KEY LOGIN OK
sudo tw fix confirm ID              # run it from a NEW SSH session; asks ACCESS OK
sudo tw fix rollback ID
```

- Each fix is one small file in `/etc/ssh/sshd_config.d/`. Tunewright never edits the main `sshd_config` and never overwrites a file it did not write.
- The configuration is checked with `sshd -t`, the running sshd reloads it, and `sshd -T` must show the new value. If an earlier setting wins, the fix is undone at once.
- A persistent systemd timer undoes the change after 5 minutes unless you confirm from a NEW session. Your current session stays open throughout.
- Password login is not turned off until an SSH key exists in `authorized_keys` and the log shows a successful key login in the last 7 days. Both password and keyboard-interactive logins are turned off together.
- Root login is not turned off when no other account has sudo rights.
- `firewall-ufw` turns ufw on only from the off state (so none of your rules is touched). It allows every port that listens on a public address right now plus the SSH port, denies other incoming traffic and keeps outgoing traffic open. It has the same 5-minute timer: unless you confirm from a NEW session, ufw is switched off and only the rules Tunewright added are removed. Start a node's clients before using it, so their peer-to-peer ports are listening. Containers that publish ports can bypass ufw.
- `auto-updates-on` writes one apt file that turns on daily package-list refresh and unattended security updates. It needs the `unattended-upgrades` package to be installed already (Tunewright installs no packages) and never reboots.

## Custom kernel (advanced, optional)

Only the `low-latency` profile has a kernel template; for the other purposes a stock kernel is enough and Tunewright says so.

```sh
tw kernel check                                   # read-only; also lists what fallback cannot cover
tw kernel template low-latency
tw kernel export-config                           # copy this server's config for the build machine
tw kernel build-script low-latency --kernel 6.12.3   # writes a script; run it on ANOTHER machine
sudo tw kernel install linux-image-6.12.3-tw-low-latency_*.deb   # beside the old kernel
sudo tw kernel trial 6.12.3-tw-low-latency        # arms ONE boot; you reboot yourself
sudo tw kernel measure                            # after the trial boot
sudo tw kernel promote                            # only after a clean measurement and MAKE DEFAULT
sudo tw kernel revert
```

Tunewright never compiles a kernel and never reboots. The build script downloads the source from kernel.org and stops if the PGP signature check fails. The kernel gets the suffix `-tw-<profile>` and installs next to the old one. The old kernel stays the default until `promote`, so a kernel that fails to start falls back to it on the next boot. Install checks free space in `/boot`, `update-initramfs`, Secure Boot (an unsigned kernel is refused at boot) and lists DKMS modules (they need the headers package from the same build).

**What this fallback does not cover:** a kernel that starts and later hangs; one that boots without a working network or SSH; a damaged boot loader; an initramfs missing your disk or encryption drivers; a server you cannot reach with a console or rescue mode. Do not try a custom kernel without console access.

## Limits

- Ubuntu 24.04 and Debian 13 only. x86-64 is tested in QEMU guests. aarch64 was checked on Ubuntu 24.04 in Multipass on Apple Silicon, not on Debian. Other systems get diagnostics, not changes.
- Tunewright is tested in QEMU virtual machines. A virtual machine does not show real CPU governor, IRQ, disk controller or network behaviour. Charts from a VM prove the program works, not that your hardware gets faster. The program says so when it detects a hypervisor.
- A measurement error, a timeout or a different target means "unconfirmed"; the program then recommends a rollback.
- Settings that need evidence (swap pressure, NVMe, a running database or file service, bare metal) stay off without it.
- Reboot-dependent settings need separate consent; Tunewright never reboots the server.
- Ethereum nodes: Tunewright never reads, copies or prints keys, keystores or passwords and never starts, stops or restarts clients or validators. Testnet is the default; mainnet needs a separate typed confirmation.
- The auto-rollback timer protects network and SSH changes. It cannot help when the server hangs or the machine is unreachable at the network level.
- The update, service, history and daily check features have unit tests only; try them in a VM first.
- Not covered yet: other bootloaders than GRUB and non-Debian-family systems.

```sh
cargo build --release -p tw
sudo install -m 0755 target/release/tw /usr/local/bin/tw
sudo tw                          # guided wizard for beginners (TUI)
sudo tw run --profile low-latency  # the same nine steps in the CLI
tw scan                          # diagnostics, read-only
tw plan low-latency              # explanations, support, risks and available changes
sudo tw bench                    # baseline CPU/system measurement and installed tools
sudo tw bench --iperf-peer HOST  # 5 network tests of 5 seconds each
sudo tw bench --fio-scratch      # 5 temporary 16 MiB files, one at a time
sudo tw apply low-latency        # shows the plan and requires typing APPLY
sudo tw bench --after            # compare a measurement after the changes
sudo tw rollback ID              # restore the previous values
```

Profiles live in `/etc/tunewright/profiles/*.toml`; the built-in profiles are a safe fallback. TOML contains only typed rules and an allowlist. Arbitrary shell commands from profiles are never executed.

## The wizard and `tw run`

`sudo tw` opens the wizard. `sudo tw run --profile <name>` walks the same nine steps in the terminal:

1. Check (read-only scan and audit)
2. What the server is for (profile: `web`, `database`, `blockchain`, `low-latency`, `files` / `file-server`, or `common` for diagnostics only)
3. Measure before
4. Plan (with a short glossary of the terms used)
5. Consent
6. Apply
7. Access check (after network changes you must confirm in a NEW SSH session)
8. Measure after
9. Keep or roll back

Consent is given by typing exact words: `MEASURE` before any load, `APPLY` for changes, `WITH REBOOT` for settings that need a reboot, `ACCESS OK` after the SSH check, and finally `KEEP` or `ROLLBACK`. Any other answer, including end of input, means "no". Dangerous actions are never selected by default. `tw run` needs root. In the wizard, press `m` then capital `M` to measure, `!` to apply, `k` to keep and `r` to roll back.

### Look of the wizard

The wizard shows a gradient step gauge, icons, colored charts and a diagram of the change per metric. Press `v` to cycle the views, `Tab` to move between windows, `?` for the key list and `i` to switch icons. The icons are Font Awesome glyphs from a [Nerd Font](https://www.nerdfonts.com/); set that font in your terminal. Without such a font press `i` or start with `TW_ICONS=plain` to get plain characters.

## Plan and transactional apply

The built-in `web` and `low-latency` profiles use TOML version 2. Each changeable setting needs an `id`, a `key` and a `value`, or an `interface` and a `target` for CPUs and disks. The fields `summary`, `expected_effect`, `risk`, `source`, `support` and `avoid_when` explain the purpose, expected effect, risk, source, conditions and limits. See [web.toml](profiles/web.toml) and [low-latency.toml](profiles/low-latency.toml). The old version 1 format is still supported.

The text conditions help you decide. The program checks interface availability, allowed values and network load with built-in rules; it never executes commands from TOML. CPU and disk recommendations last until reboot. Rules with `reboot_required = true` need additional consent: after `APPLY` type `WITH REBOOT` in the CLI, or press `R` after `!` in the wizard. On refusal the whole bundle is cancelled. The server never reboots itself.

The plan splits settings into four groups: Apply, Already configured, Not supported, and Dangerous — skipped. Only the Apply group enters the transaction. "Already configured" means the value matches. "Not supported" means the interface or mode is missing. "Dangerous" holds conflicts and changes without enough grounds. If an active TuneD service or its PID file is found, automatic changes are blocked. This check is conservative, including for a PID file left over after a crash.

If a file in `/etc/sysctl.d` already sets a parameter, Tunewright skips it. Before writing, the program checks conflicts again under a lock. It does not replace existing files, even under its own name. On error the steps are undone in reverse order. If someone replaced a created file or changed its content, rollback keeps that file and reports an error; check the content manually and use the transaction ID from the journal in `/var/lib/tunewright/transactions`. The lock protects against parallel Tunewright commands; other programs may still change settings independently.

## What the `low-latency` profile does

- `vm.swappiness=10` if the interface exists and the value differs. Saved in `/etc/sysctl.d/91-tunewright-low-latency.conf`; the risk is that processes may be killed sooner when RAM runs short.
- CPU governor `performance` is offered only for CPUs that list it in `scaling_available_governors`. It is a temporary sysfs change that lasts until reboot, and it raises power use and heat.
- An I/O scheduler is offered only if available: `mq-deadline` for devices marked rotational, `none` for the rest. It is a temporary sysfs change. A choice made on a virtual device does not describe a real storage controller.
- `net.core.somaxconn=4096` is offered only when new overflows were seen and a socket with a known process and port is full.
- IRQ counters and the presence of irqbalance are shown for observation; affinity is never changed automatically. Huge pages are checked, but the memory reservation is never changed automatically: the application decides the needed amount.

Every applied setting is recorded in the transaction journal. `tw rollback ID` restores the previous runtime values and restores or deletes created files. For network changes an auto-rollback timer stays active until `tw confirm`. Governor and scheduler changes do not survive a reboot and can be rolled back manually before it.

## Measurements

Before every series `tw bench` warns about the load and asks you to type `MEASURE`. Any other answer or end of input cancels the run. In the wizard press `m`, read the warning and press capital `M` to confirm. While the test runs the wizard just waits for the result. Confirm network changes first, after checking SSH access, otherwise the timer may roll the settings back in the middle of a measurement.

Each test runs five times. Run on a test server or in an agreed window. Repeat the same parameters with the same targets before and after a change. For a quick check without external programs use `--cpu-only`.

| Test | When it runs | What it measures |
|---|---|---|
| Built-in CPU | Always, after consent | Five short single-thread probes of 250 ms |
| sysbench | If installed | CPU in events/s and memory in MiB/s, 2 seconds per probe, one thread |
| cyclictest | If installed | Maximum and distribution of wake-up latency over 1000 cycles per probe |
| fio | `--fio-scratch` | 4 KiB read speed and read completion time. A separate 16 MiB temporary file in /tmp is created per probe. Only that file is read, with direct I/O. If the file system does not support the mode the probe fails |
| iperf3 | `--iperf-peer HOST` | Received Mbit/s over TCP. One stream for 5 seconds, 8 second limit. The test can saturate the link |
| pgbench | `--pgbench-db twbench` | Transactions/s and latency. A database with pgbench tables must be prepared in advance. Local socket /var/run/postgresql, port 5432, role root with read access. LOGIN, CONNECT, USAGE and SELECT are enough. One client, 50 SELECT transactions, no initialization or VACUUM, read-only |
| wrk | `--wrk-url http://127.0.0.1:18080/` | Requests/s and latency. Only an approved test address without secrets. GET with no rate limit, one thread and one connection for 2 seconds. Choose a page without side effects |

External tools are installed separately. The program never creates databases, starts servers or asks for passwords. The wizard offers the built-in check, sysbench and cyclictest. For the other tests use the CLI with an explicit target.

### Example check and export

```sh
sudo tw bench --cpu-only
sudo tw plan low-latency
sudo tw apply low-latency
# If requested, check access and run sudo tw confirm ID
sudo tw bench --after --cpu-only
sudo tw report
sudo tw report --format json > comparison.json
sudo tw report --format markdown > comparison.md
```

Raw data is stored in `/var/lib/tunewright/benchmarks/{baseline,after}.json`. Save the report before taking a new baseline. Every new baseline requires a new repeat measurement. For old files without a pair identifier, run both series again. The export contains system details, addresses and process names; keep it in a private directory.

For every metric the report shows the median and the range from minimum to maximum. p95 and p99 show the latencies within which 95% and 99% of operations finish. The report gives the medians of these percentiles over the five runs. For sysbench they are approximated from a histogram. Latency is in microseconds. JSON holds individual runs, errors, summaries and verdicts. The "no difference" threshold is ±3%. For latency lower is better, for speed higher is better. This is a simple comparison rule without a test of statistical significance.

If there is an error, a timeout, an incomplete series or a different target, the report says "unconfirmed" and suggests a rollback. A missing optional program on both sides is shown as skipped. If a missing tool is requested explicitly, it is an error. A local network test, a temporary file system and QEMU do not prove a speedup on real hardware or in an application.

## Latency review, dry run, unattended use and reports

```sh
sudo tw rollback latest --only vm.swappiness   # undo one setting, keep the rest
tw scan --json; tw audit --json --fail-on-problem   # for scripts: exit 0 ok, 1 error, 2 problem found
tw diagnose --peer 10.0.0.5:5432   # read-only: what is the bottleneck right now; --json, --fail-on-problem
tw latency                      # read-only: CPU isolation, interrupts, idle states, memory, network card, time
tw latency --isolate 2-7        # check your own CPU list and show the GRUB line for it
tw plan low-latency --dry-run   # exactly which files each change touches, and lines to pin the plan
sudo tw apply low-latency --consent APPLY            # no typing; needs a saved baseline as always
sudo tw apply -c deploy.toml                         # profile, consent words and an optional pinned plan
tw report --full --profile web -o report.md          # one Markdown file with everything, including the diagnosis
tw report --full -o report.html                      # the same as a self-contained HTML page
tw profile check my-profile.toml                     # validate a custom profile and see what it does here
tw updates cve                  # waiting security updates by CVE, those already used in attacks first; --json
sudo tw disk --json             # what can be cleaned; sudo tw clean apt-cache journal (word CLEAN)
tw tree /var                    # sizes inside a folder; sudo tw delete PATH removes data (word DELETE)
sudo tw logrotate list          # large logs and whether anything rotates them; add PATH (word ROTATE)
tw health                       # failed services and containers, with their last lines
sudo tw backup setup --path /etc --path /srv   # nightly archives on this server; verify, restore, off
sudo tw compliance              # a selection of common CIS recommendations (not the full benchmark); --fix ID, --undo ID
```

`tw latency` never changes anything. Boot parameters (`isolcpus`, `nohz_full`, `rcu_nocbs`, `irqaffinity`) are only printed: a wrong choice can stop the machine from booting, so you apply them by hand, with console access and the old boot entry kept. It reports idle states, turbo, huge pages, NUMA balancing, KSM, the clock source, chrony/PTP, the network card's interrupt coalescing, offloads and queues, the open-file limit, access-time mounts and TCP congestion control, each as a candidate to measure, not as a promise. On a virtual machine the hardware advice is withheld.

A config file for `tw apply -c` looks like this. If `expect_plan` is present, the plan on the host must match it exactly or nothing is changed:

```toml
profile = "low-latency"
consent = ["APPLY"]
expect_plan = ["vm.swappiness 60 -> 10"]
```

## Testing

More VM modes: `cargo xtask vm <distro> fix` (Rust; SSH fixes with a real rollback timer), `cargo xtask vm <distro> kernel` (trial boot, fallback, promote and revert with a second distribution kernel), `cargo xtask vm <distro> release` (the released static file in a clean guest without Rust), `node`, `show` (records the TUI for screenshots).

Unit and mutation tests of apply and rollback run in CI on a disposable file fixture. QEMU e2e runs real Ubuntu 24.04 and Debian 13 guests and compares the state before and after rollback. Apply and rollback are never exercised on a working host.

### Quick local check

```sh
cargo test --workspace --locked
tests/quick-vm.sh ubuntu-24.04
tests/quick-vm.sh debian-13
```

The VMs need QEMU x86-64, qemu-img, cloud-localds, genisoimage, Python 3, curl, flock and OpenSSH. Run the script as a normal user. It builds the current `tw`, verifies the image checksum on first run and saves a snapshot of the booted VM before `tw` is installed. A repeat run restores the snapshot and delivers a fresh binary. Without KVM, TCG software emulation is used (much slower).

Inside the VM the script runs scan, bench, plan, apply, bench --after and rollback for low-latency. It checks that swappiness goes 60 → 10 → 60 and that the settings file is removed. Full scenarios with reboot, SSH loss, crashes and iperf3 stay in `tests/e2e-qemu.sh`.

The image, snapshot and test SSH key cache lives in `${XDG_CACHE_HOME:-$HOME/.cache}/tw-vm`. After a QEMU version or acceleration mode change, delete the matching VM directory from the cache (with the VM stopped) to recreate the snapshot.

### Profile engine check in a VM

```sh
tests/quick-vm.sh ubuntu-24.04 profiles
tests/quick-vm.sh debian-13 profiles
```

This mode needs gcc on the machine that runs it. It reboots only the guest, compares boot IDs and checks confirmation, rollback, a sysctl conflict, detection of a test service named TuneD, and separate consent. To test a failure in the middle of a bundle, the library from `tests/fail-scheduler.c` makes a scheduler write fail inside the VM. The test expects a virtual disk with `mq-deadline` available.

### Wizard and `tw run` check in a VM

```sh
tests/quick-vm.sh ubuntu-24.04 run
tests/quick-vm.sh debian-13 run
```

Runs `tw run` through refusal without root, refusal at measurement, refusal at consent, the full path with rollback, keep followed by manual rollback, diagnostics-only mode and the `file-server` alias. Then it drives the TUI through a pseudo-terminal (`tests/tui-flow.py`): apply is refused without a baseline, the baseline is saved, swappiness goes 60 → 10, `k` keeps the change and rollback restores 60. The TUI test checks system state (files, swappiness) rather than screen text, because the terminal library redraws only changed cells.

### Benchmark check in a disposable VM

```sh
tests/quick-vm.sh ubuntu-24.04 bench
tests/quick-vm.sh debian-13 bench
```

The first run installs packages inside the guest, prepares a PostgreSQL test database and local HTTP and iperf3 servers, and saves a separate `bench` snapshot. Later runs load a fresh binary. The test checks refusal of the load, five probes of every tool before and after low-latency, both export formats and rollback. The scripts bench-setup.sh and bench-guest.sh are for the guest only.
