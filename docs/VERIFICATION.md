# Verification

## Capabilities

| Capability | State |
|---|---|
| Synthetic PCM through ring and encoder to WAV | implemented, verified |
| Playback state machine and queue | implemented, verified against a model; drives `play` |
| Local files: MP3, FLAC, WAV, Ogg Vorbis, Opus, AAC-LC, ALAC | implemented, verified on encoded files of a known signal |
| Files streamed to a Sonos group; pause, resume, skip, seek | implemented, verified against a simulated speaker; playing and a pause of several minutes worked on a real Sonos |
| System sound to a Sonos group | implemented, verified from real PipeWire and PulseAudio into the ring, and from a simulated service to a simulated speaker; not tried on a real Sonos |
| Sonos search, listing by typed IP, choice by name or IP | implemented, verified against a simulated speaker |
| Test tone streamed to a Sonos group | implemented, verified against a simulated speaker; heard on a real Sonos from a Raspberry Pi 4 |
| Generic UPnP renderers, gapless playback, volume readback | not implemented |
| Local output | not implemented |
| Spotify | not implemented; native playback may be blocked, see DECISIONS.md |
| Terminal interface, spectrum, artwork | not implemented |

## Evidence for system sound, 2026-12-27

Environment: macOS on Apple silicon for the simulated tests; Ubuntu 24.04 x86_64 CI
runners for the real sound services, with outputs that have no hardware
([run 52064148881](https://github.com/OwenWeis24/ad-hoc-tunes/actions/runs/52064148881)).

| Check | Result |
|---|---|
| One second played by `paplay` and recorded, PipeWire 1.0.5 | PASS: every sample identical |
| The same, PulseAudio 16.1 | PASS after the first 20 ms, which are missing when sound follows silence. The likely cause is that PulseAudio's monitor does not repeat what it had already passed on as silence |
| Changing the default output, both services | PASS: followed at once |
| A muted output without hardware, both services | recorded as silence, so muting is no way to hear only the Sonos |
| Recording and encoding 10 s, unoptimised test build | under 0.1 s of processor time; nothing dropped |
| Simulated service to simulated speaker | PASS: no sample missing after the first |
| Pause here, pause and stop from the app, service restart, service gone, other music started | PASS, `tests/system_stream.rs` |
| Release binary, macOS ARM64 | 3,162,920 bytes stripped |

The delay between the computer and a real speaker is not known. By design it is at least
the buffer, half a second by default.

CI repeats the real-service checks on every push. To run them on a throwaway machine
(they add outputs): `cargo test --test system_stream -- --ignored --nocapture`.

## Evidence for playing files, 2026-12-26

**On real hardware, 2026-12-27:** the Director reported that pausing for a few minutes
"worked fine". The machine, file, speaker model and output were not recorded.

Environment: macOS on Apple silicon, rustc 1.100.1, and the CI runners named below.
The simulated speaker plays at eight times normal speed. The table does not show how a real
Sonos pauses, resumes or reports its position.

| Check | Result |
|---|---|
| Tests, macOS | PASS, 68 of 68 (66 in the package, 2 in `xtask`); `cargo xtask verify --strict` passes all 7 checks |
| CI on native x86_64 and ARM64 Ubuntu runners | PASS, all 7 checks on both, revision `3b85787`, [run 52060920483](https://github.com/OwenWeis24/ad-hoc-tunes/actions/runs/52060920483) |
| Decoded audio against the original signal, 8 files | PASS: aligned to the frame; FLAC and ALAC within 16-bit rounding |
| Reading from 4 positions against reading from the start | PASS: identical, Opus within 16-bit rounding |
| Received stream against the file, across pause, reconnect and seek | PASS: byte for byte |
| `tests/player.rs`, 8 copies at once, 3 rounds | PASS, 24 of 24 |
| 17,500 damaged files, 2,500 of each of 7 fixtures, overflow checks on | PASS: no crash or endless loop |
| Decoding 5 minutes, release build, one core | FLAC 0.19 s, AAC 0.20 s, FLAC at 96 kHz with rate reduction 1.5 s |

An earlier damage run, with different random damage, made Symphonia's MP4 reader overflow
an addition (`stts.rs`, only with overflow checks). Such failures are now caught and
reported for that file.

Defects found by these tests and fixed:

- Opus kept its encoder delay and padding, because its decoder leaves both to the caller.
- MP3 lengths counted from packets were 551 frames too long when a LAME header was present.
- A second pause made in the Sonos app was not noticed.
- Resuming just after the speaker had dropped a paused stream started it from its beginning.

The fixtures in `tests/audio` hold two seconds of the signal described in `tests/media.rs`.
macOS `afconvert` made the FLAC, ALAC and AAC files; the crates `mp3lame-encoder` 0.3.0,
`vorbis_rs` 0.5.6 and `ropus` 0.14.0 made the others.

## Evidence for network output, 2026-12-27

**On real hardware:** the Director ran it on a 64-bit Raspberry Pi 4 and reported that
the test tone played on their Sonos "almost instantly". This is a listening
observation. Start delay was not measured, and the command output, search result,
speaker model and exact revision were not recorded.

The checks below use the same environment as the foundation evidence and a simulated
speaker, so they do not show how a real Sonos behaves.

| Check | Result |
|---|---|
| `cargo xtask verify --strict` | PASS, all 7 checks |
| Tests, x86_64 | PASS, 40 of 40 (38 in the package, 2 in `xtask`) |
| Tone received by the simulated speaker | PASS, byte for byte equal to the `test-tone` file |
| Real multicast between network namespaces, speaker on the non-default of two interfaces | PASS, found and streamed to by name |
| Same, behind a stateful firewall with no rules | search finds nothing; typed IP lists the speaker; streaming reports "never connected" |
| Same, with TCP and UDP 5901 allowed | PASS |
| Release binary size, x86_64 | 1,253,784 bytes stripped (was 352,096); 9,625,352 with line tables |

The namespace checks were run by hand; CI covers the rest with unicast on loopback.

First runs on a Windows PC, 2026-12-27, WSL2 with Ubuntu 24.04: the build and
tests passed. `speakers` found nothing on what appeared to be the default NAT
network. A later search by the Director, while switching to mirrored networking,
also found nothing; the cause is not known. An empty search now reports what it sent
and received on each network, because its message could not tell these cases apart.

Defect found by the tests and fixed: a speaker that hung up early was reported as
finished, because the unread audio had already reached the kernel's send buffer.
The server now also checks how the receiver closed the connection.

## Evidence for the foundation, 2026-12-27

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
| Real Sonos: system sound: start, delay, stutter, long runs, 48 kHz, pause from the app | only the Director uses real speakers; not tried yet |
| Real Sonos: seek, position, track changes while playing files | not reported yet |
| Real Sonos: groups, stereo pairs, interruption, measured start delay | only one successful tone has been reported |
| Raspberry Pi 4: test suite, timing, CPU, memory | only the test tone has been reported from it. CI builds and tests on ARM64 Ubuntu, which says nothing about its timing, Raspberry Pi OS or real speakers |
| System sound with real sound hardware and its volume control | CI runners have none |
| Local audible output, microphone, Spotify account | no hardware or account, and no code yet |
| Latency, CPU and memory targets | only the recording cost above is measured; the rest needs real hardware |

## ARM64 under emulation

```sh
apt install gcc-aarch64-linux-gnu qemu-user qemu-user-binfmt
export QEMU_LD_PREFIX=/usr/aarch64-linux-gnu
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=qemu-aarch64
cargo test --locked --target aarch64-unknown-linux-gnu
```
