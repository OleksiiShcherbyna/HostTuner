# Tunewright (`tw`)

One Rust binary for checking and carefully tuning Ubuntu 24.04 and Debian 13 x86-64 servers. The current version covers diagnostics, the low-latency profile (v0.2), the web queue profile, repeated benchmarks with reports, and a guided wizard. Later stages are described in [ROADMAP.md](ROADMAP.md).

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

## Testing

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
