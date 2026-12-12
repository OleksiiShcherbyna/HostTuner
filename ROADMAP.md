# Tunewright roadmap

This roadmap separates planned work from features available in the current binary. A phase is complete only after its supported settings have safe apply/rollback paths and disposable-VM coverage; unavailable hardware or effects that a VM cannot measure must remain explicitly unverified.

## v0.2 — novice TUI, measurements, low-latency profile

- Turn the TUI into a Russian-language guided flow: scan, explain the proposed change and risk, measure before, preview, explicit confirmation, apply, measure after, and show rollback instructions.
- Add bounded benchmarks for `fio`, `sysbench`, `iperf3`, and `cyclictest`. Never run a network test without an explicitly supplied peer. Never run a write benchmark on a block device; disk tests use a disposable scratch file and require an explicit opt-in.
- Add a low-latency profile for CPU frequency governor, IRQ handling, swappiness, huge pages, I/O scheduler, and network queues.
- Before offering a change, check whether the required kernel/sysfs/procfs interface and requested value are available. Unsupported controls are explained and skipped.
- Record a baseline and a post-apply measurement. Compare only like-for-like samples; report “not measured in this VM” for effects such as physical CPU governor behavior or real-device IRQ latency that a virtual machine cannot establish.
- Journal each runtime and configuration change and restore its exact previous state through `tw rollback`. Do not run profile-provided shell commands.
- Exercise mutations only in disposable QEMU guests or CI on Ubuntu 24.04 and Debian 13.

## v0.3 — workload profiles

- Add workload-specific `web`, `database`, `blockchain`, and `file-server` profiles.
- Require workload evidence and show app-level limits before suggesting kernel queue changes.
- Keep every setting typed, allowlisted, measurable where possible, and independently reversible.

## v0.4 — security profile

- Add read-first checks and carefully staged controls for SSH, firewall, package updates, and permissions.
- Require recovery access and transaction rollback for any change that can lock out administration.
- Never disable the firewall or weaken CPU vulnerability mitigations automatically.

## v0.5 — kernel builder

- Add reviewed `.config` templates and an optional `menuconfig` workflow.
- Set a distinct kernel release suffix with `LOCALVERSION="-tw-<profile>"`.
- Build and install a parallel kernel, retain the known-good kernel, perform one trial boot, and arrange automatic rollback if the trial is not confirmed.
- Detect Secure Boot and explain signing/enrollment requirements. Do not bypass Secure Boot.

## End-to-end target

`tw run --profile <name>` will guide the operator through scan, baseline, plan, preview, confirmation, apply, post-change measurement, and rollback instructions. It will not silently apply changes.
