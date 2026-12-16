# Release checklist (for a person without experience)

Nothing here publishes anything by itself. Do each step in order and tick it off.
Stop and ask for help if a step does not give the result shown.

## A. Before you build

- [ ] You are on your own computer or a test machine, not on a production server.
- [ ] `git status` shows no unexpected changes.
- [ ] `cargo fmt --check` prints nothing.
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` ends without errors.
- [ ] `cargo test --workspace --locked` ends with `test result: ok`.
- [ ] `CHANGELOG.md` has the right version at the top and today's changes.
- [ ] The version in `Cargo.toml` matches the changelog.

## B. Build the release file

- [ ] `rustup target add x86_64-unknown-linux-musl` (once).
- [ ] `tests/release.sh` ends with a line like `dist/Tunewright-X.Y.Z-server-linux-x86_64` and `OK` for the checksum.
- [ ] `dist/` now holds the binary and `SHA256SUMS`. Do not rebuild after the next step: you test THIS file.

## C. Test the same file in clean virtual machines

- [ ] `tests/quick-vm.sh ubuntu-24.04 release` ends with `PASS release`.
- [ ] `tests/quick-vm.sh debian-13 release` ends with `PASS release`.
- [ ] Both logs in `artifacts/release/` show `PASS checksum accepts the release and rejects a modified copy`.
- [ ] Optional but recommended: `fix`, `kernel`, `run` and `profiles` modes also pass on both systems.

## D. Read it once as a newcomer

- [ ] Open `README.md`. Can you find: install, first commands, how to roll back, the limits?
- [ ] Run `tw scan`, `tw audit` and `tw plan low-latency` in a test VM. Do the texts make sense?

## E. Decide (a human must do this)

- [ ] You accept the limits listed in the README ("Limits").
- [ ] You choose where the files will be published and who may download them.
- [ ] Only then publish `dist/Tunewright-*-server-linux-x86_64` together with `dist/SHA256SUMS`, and tag the version in git.

Never publish a file you did not test in step C. Never skip the checksum.

## Releases on GitHub

`git tag v0.1.0 && git push github v0.1.0` starts the `Release` workflow. It builds the Linux window and both
static `tw` files (the Mac image: the manual "macOS app" workflow), writes one `SHA256SUMS` and publishes the release at once, so push the tag only after steps A to E.
To try the build without a release: Actions, Release, Run workflow.

## Signing the checksum file

Maintainer only; the private key never leaves the maintainer's machine.

    tests/release.sh                                  # builds dist/ and SHA256SUMS
    tests/sign.sh sign ~/.ssh/release_ed25519         # writes dist/SHA256SUMS.sig
    tests/sign.sh verify ~/.ssh/release_ed25519.pub   # what a downloader does

Publish `SHA256SUMS`, `SHA256SUMS.sig` and the public key (with its fingerprint on a second channel).
