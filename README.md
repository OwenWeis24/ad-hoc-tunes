# ad-hoc-tunes

A Linux-first music TUI, written in Rust, that will play Spotify, local files
and system audio to local devices and to Sonos/UPnP speakers.

**Status: foundation only.** The binary can write a test tone. It cannot play
music, find speakers or show an interface yet. The capability table in
[docs/VERIFICATION.md](docs/VERIFICATION.md) is the current truth.

## Build and run

Needs [rustup](https://rustup.rs) and a C linker (`apt install build-essential`).
`rust-toolchain.toml` selects the compiler. No system audio libraries are needed yet.

```sh
cargo build --release --locked
./target/release/ad-hoc-tunes test-tone /tmp/tone.wav 2
```

The command refuses to overwrite an existing file. Exit codes: 0 success,
1 failure, 2 wrong arguments.

## Verify

```sh
cargo install --locked cargo-deny@0.22.3   # once, for the dependency audit
cargo xtask verify                          # add --strict to also fail on NOT_RUN
```

Results are printed and written to `target/verify/report.json`.

## Documents

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): modules, data flow, invariants
- [docs/DECISIONS.md](docs/DECISIONS.md): decisions, reasons and open questions
- [docs/VERIFICATION.md](docs/VERIFICATION.md): capabilities, evidence, checks not run
