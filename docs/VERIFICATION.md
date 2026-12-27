# Verification

## Capabilities

| Capability | State |
|---|---|
| Synthetic PCM through ring and encoder to WAV | implemented, verified |
| Playback state machine | implemented, verified against a model; not connected to engines |
| Stream-evidence classification | implemented, unit-tested; no network code uses it yet |
| Discovery, Sonos/UPnP, HTTP streaming | not implemented |
| Local files, local output, system capture | not implemented |
| Spotify | not implemented; native playback may be blocked, see DECISIONS.md |
| Terminal interface, spectrum, artwork | not implemented |

## Evidence, 2026-12-27

Environment: Ubuntu 24.04.5 virtual machine, x86_64, 4 cores, Linux 6.18.44,
rustc 1.100.1.

| Check | Result |
|---|---|
| `cargo xtask verify --strict` | PASS, all 7 checks |
| Tests, x86_64 | PASS, 19 of 19 (17 in the package, 2 in `xtask`) |
| Package tests, ARM64 under QEMU 8.2.2 | PASS, 17 of 17 |
| CI on native x86_64 and ARM64 runners, revision `114ebb4` | PASS, [run 52046344885](https://github.com/OwenWeis24/ad-hoc-tunes/actions/runs/52046344885) |
| State-machine exploration | PASS, 122,453 histories |
| Mutation: remove the stale-session check | the exploration test fails, as it should |
| Release binary size, x86_64 | 352,096 bytes stripped; 4,576,000 with line tables |

## Not run

| Check | Why |
|---|---|
| Raspberry Pi | none available; other ARM64 results say nothing about its timing |
| Audible output, Sonos, microphone, Spotify account | no hardware or account, and no code yet |
| Latency, CPU and memory targets | nothing real-time runs yet, so there is nothing meaningful to measure |

## ARM64 under emulation

```sh
apt install gcc-aarch64-linux-gnu qemu-user qemu-user-binfmt
export QEMU_LD_PREFIX=/usr/aarch64-linux-gnu
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=qemu-aarch64
cargo test --locked --target aarch64-unknown-linux-gnu
```
