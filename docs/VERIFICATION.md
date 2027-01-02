# Verification

## Capabilities

| Capability | State |
|---|---|
| Synthetic PCM through ring and encoder to WAV | implemented, verified |
| Playback state machine, queue, shuffle, repeat | implemented, verified against a model; drives `play` and the interface |
| Local files: MP3, FLAC, WAV, Ogg Vorbis, Opus, AAC-LC, ALAC | implemented, verified on encoded files of a known signal |
| Files on this computer; pause, skip, seek, volume, change of output | implemented, verified through real PipeWire and PulseAudio services with outputs that have no hardware; not yet heard |
| Terminal interface with spectrum | implemented, verified by drawing into memory and by hand in a terminal (tmux) |
| Visualizer: 25 scenes, music or system audio | implemented, verified by drawing into memory and by hand with sound from another program through real PulseAudio and PipeWire services |
| Wallpaper: 6 looks and random ones, a mix, 51 settings | implemented, verified by drawing into memory, as pictures, and by hand in a terminal with sound from another program |
| Windows 11: everything above and system sound | implemented, verified on one computer with real outputs, and with a simulated speaker; see below |
| macOS: everything above and system sound | implemented, verified on one computer with real outputs, and with a simulated speaker; see below |
| Files streamed to a Sonos group; pause, resume, skip, seek | implemented, verified against a simulated speaker; playing and a pause of several minutes worked on a real Sonos |
| System sound to a Sonos group | implemented, verified from real PipeWire and PulseAudio into the ring, and from a simulated service to a simulated speaker; not tried on a real Sonos |
| Sonos search, listing by typed IP, choice by name or IP | implemented, verified against a simulated speaker |
| Test tone streamed to a Sonos group | implemented, verified against a simulated speaker; heard on a real Sonos from a Raspberry Pi 4 |
| Gapless tracks on this computer, and on a Sonos through the interface | implemented for tracks of the same sample rate; verified against simulated and real sound services and a simulated speaker |
| Computer output switched to a Sonos; both volumes | implemented, verified on real PulseAudio and PipeWire with a simulated speaker; not tried on a real Sonos |
| Generic UPnP renderers, gapless `play --on <speaker>` | not implemented |
| Spotify | not implemented; native playback may be blocked, see DECISIONS.md |
| Artwork, playlists | not implemented |

## Evidence for the scenes of water and physics, 2027-01-02

Linux x86_64 container with 4 cores, Rust 1.100.1. Made-up music; **no real music, and no Raspberry
Pi, Windows or Mac was used.** Every new scene was looked at as pictures in `ascii` and `dots`.

| Check | Result |
|---|---|
| `cargo xtask verify` | PASS, 9 of 10; the dependency audit was NOT_RUN, because `cargo-deny` is not installed. No dependency changed |
| `cargo test --release --test scenes ten_minutes -- --ignored` | PASS for all 25 scenes, with music and in silence |
| Light that passes a black hole | falls in below 5.196 masses, and beyond 15 is turned aside as the first two terms of the series say, within 12% |
| Double pendulum, 16 s | keeps its energy within 2%; a difference of 0.0006 in the start grows beyond 1 |
| Electron in 3d z squared | mean squared cosine within 0.03 of the exact 11/21 |
| Slopes of the plate and the sea, speeds of both cores | fit the change of height and place |
| Sand | lies at less than 0.3 times the swing of evenly spread sand |

Time for one picture of 120x40 characters, each scene alone, mean of 300 pictures or more. The
limits after which a scene becomes coarser are 20 ms in `ascii` and 8 ms in `dots`.

| Scene | `ascii` | `dots` |
|---|---|---|
| `surf` | 1.1 ms | 5.0 ms |
| `ocean` | 1.3 ms | 4.4 ms |
| `black-hole` | 0.4 ms | 3.8 ms |
| `chladni` | 1.0 ms | 1.5 ms |
| `galaxies` | 0.2 ms | 0.5 ms |
| `pendulums` | 0.1 ms | 0.5 ms |
| `hydrogen` | 0.4 ms | 0.8 ms |
| `gyroid` | 0.4 ms | 2.9 ms |
| `donut`, for comparison | 0.5 ms | 2.1 ms |
| `sponge`, for comparison | 0.6 ms | 4.4 ms |

The first picture of `chladni` and `hydrogen` takes 7 to 11 ms, because the sand and the cloud are
brought into shape before they are shown.

Defect found by the long run and fixed: the plate of `chladni` slowly turned until it was seen from
its edge, and the window was then almost empty.

## Evidence for checking the speaker's delay while it plays, 2027-01-02

**No real Sonos was used.** The speaker is simulated, in the unit tests of `cast::clock` with
simulated time. Windows 11 x86_64, and Ubuntu under WSL 2 on the same computer, Rust 1.100.1.

| Check | Result |
|---|---|
| `cargo xtask verify` on Windows | PASS, 9 of 10; the dependency audit was NOT_RUN, because `cargo-deny` is not installed. No dependency changed |
| `cargo test --locked` on Linux | PASS |
| `tests/macos.rs`, `tests/windows.rs`, real sound services, CI | NOT_RUN; macOS only passed the type check |
| Steady speaker, 10 simulated minutes | 60 to 200 timed questions, beside about two polls a second |
| Jumps of -250 to +1500 ms | the new delay is known within 50 ms, 20 s later |
| Drift of 100 ppm either way for a simulated hour | never off by 50 ms |
| A tenth of the answers lost and a tenth taking 400 ms | never off by 50 ms |
| Simulated speaker that falls 400 ms behind | the new delay is told within 12 s |
| Simulated speaker that no longer tells its position | its stop is still noticed |

Defect found by reading and fixed: when a speaker gave no position while its delay was being
measured, the same question was repeated without a pause and nothing else was asked, so a speaker
that stopped was not noticed. The last test in the table fails with the code from before.

## Evidence for example data, 2027-01-02

Searched in every tracked file: IP and MAC addresses, host names, home folders, emails, keys, and
speaker names and ids. The only fixed network address in the program is the SSDP multicast address
239.255.255.250, which the protocol defines. Tests use loopback and the addresses reserved for
documentation (192.0.2.0/24, 198.51.100.0/24). Examples and tests use invented room names.

`cargo xtask verify --strict` on Linux x86_64, Rust 1.100.1: PASS, all 10 checks. The ignored tests
that need real sound services were NOT_RUN, and CI has not run this change.

The history was rewritten on this day to apply the same rules to earlier revisions. The revisions
named below have their new ids; the CI runs linked beside them show the ids from before.

## Evidence for macOS, 2027-01-01

MacBook Air, Apple silicon, macOS 26.6.2, Rust 1.100.1. Output: the built-in speakers, and a second
one made by the tests that plays on them. **No real Sonos was used and nobody listened:** the
outputs were recorded. The sound tests ran in a terminal with the permission to record.

```sh
cargo xtask verify --strict
cargo test --test macos -- --ignored --nocapture --test-threads 1   # changes volume and output for moments
```

| Check | Result |
|---|---|
| `cargo xtask verify --strict` on macOS, 10 checks | PASS; the type checks for Linux and Windows compile only |
| A file of 5 s with a pause of 0.7 s, on the default and on a named output | 5.89 s and 5.85 s; playing after 0.07 s and 0.06 s |
| Recording a tone of 0.0061 at volume 30%, muted at 0, and at 44.1 kHz | 0.0061 each time, right pitch, nothing dropped |
| Volume up and down; turning it up ends a mute | PASS |
| Default output changed while playing and recording | PASS, both follow |
| System sound to a simulated speaker | 137,980 samples, no gap |
| Detour: silent, default output, unplugged output, second output, end, SIGKILL | PASS; passed on at the same level, recorded once, nothing left behind |
| `--version`, `outputs`, `test-tone`, `play` with its keys, `visualize --list`, wrong arguments | PASS, with the documented exit codes |
| Interface with the sound of another program, visualizer, wallpaper, in a simulated terminal | PASS; no process left after `q`, Ctrl-C, SIGKILL and a closed terminal |
| Without the permission | says what to allow; nothing is muted |
| Load at 160x50, `balanced`: silent main page, main page, `donut`, wallpaper, `knot` in dots | 3, 6, 14, 10, 14% of one core |

A virtual output with an input, installed by another program, made macOS ask for the microphone.
`hold-output` waited for the answer and did not react to SIGTERM meanwhile. The cause is in
DECISIONS.md, 21.

Defect found by these checks and fixed: the delay file never counted on macOS, which has no `/proc`.

CI of revision `639d937`, [run 53208936698](https://github.com/OwenWeis24/ad-hoc-tunes/actions/runs/53208936698):
PASS on Linux, with its real sound services, and on Windows. FAIL on macOS 26 in one of the tests
in `tests/player.rs`, which expected the simulated speaker to reach second 2 within half a second. That machine
was slower. The test now waits until the player reports second 2; its checks are the same.

## Evidence for Windows, 2027-01-01

Windows 11 Pro 10.0.26300, x86_64, Rust 1.100.1, PowerShell 5.1. Outputs: Realtek speakers (the
default) and a monitor over HDMI. **No sound was played on a real Sonos, and nobody listened:**
the outputs were recorded.

```powershell
cargo xtask verify --strict
cargo test --test windows -- --ignored --nocapture --test-threads 1   # mutes outputs for moments
```

| Check | Result |
|---|---|
| `cargo xtask verify --strict` on Windows, 9 checks | PASS |
| `cargo clippy` and `cargo test` of the same tree on Ubuntu 24.04 in WSL, with simulated sound services | PASS |
| A file of 5 s with a pause of 0.7 s, on the default and on a named output | 6.4 s and 5.9 s; sound began after 0.63 s and 0.14 s |
| Recording while the output is unmuted, muted, unmuted | PASS, 48,000 samples per second each time |
| Volume up and down; turning it up ends a mute | PASS |
| System sound to a simulated speaker | 138,176 samples, no gap |
| Detour: silent, default output, unplugged output, second output | PASS; the sound arrives on the second output |
| Detour: a mute of the user stays, ours ends with the program, and at the next start after a kill | PASS |
| From PowerShell: `--help`, `--version`, `outputs`, `test-tone`, `play`, `visualize --list`, wrong arguments | PASS, with the documented exit codes |
| `speakers` on a home network | found the Sonos speakers on it |
| `stream-system` to an address without a speaker | a clear error, exit code 1 |
| Interface, visualizer with the sound of another program, wallpaper, in a PowerShell tab | PASS; no process left after Ctrl-C and after closing the tab |
| Waiting between pictures, where 60 and 30.3 per second are wanted | 58.2 and 29.8; with the console's own wait 39.3 and 24.4 |
| Load of `knot` in dots, `quality` | 13% of one core |
| Load of the silent main page | 4% of one core, before the change of the wait |

CI afterwards, revision `7a2798e`,
[run 53205216791](https://github.com/OwenWeis24/ad-hoc-tunes/actions/runs/53205216791): PASS on
Windows Server 2025 without sound, and on Ubuntu 24.04 on x86_64 and ARM64. The real PipeWire and
PulseAudio tests also pass there, so the split for Windows changed nothing on Linux.

## Evidence for the visualizer and the main page, 2026-12-29

Environment as for the interface below: outputs without hardware, and speakers simulated by
two independent programs, `tests/mock` and a script. **No real Sonos has been used for this.**

| Check | Result |
|---|---|
| `cargo xtask verify --strict` | PASS, all 7 checks; 188 of 188 tests, and the 9 slow or real-service ones that are ignored by default |
| Real-service tests on PulseAudio 17.0: `tests/output.rs`, `tests/system_stream.rs` | PASS |
| Every scene for ten minutes, in silence and with music: never under 4% full, no jump | PASS |
| With music, how much of a scene has not moved for a second, in all scenes and during morph, dissolve, melt, iris and wipe | under 12% at the worst moment |
| A change begins without a jump, also in the middle of another | PASS |
| Wallpaper, every look for two minutes, with music and in silence: never dark, no jump over a quarter of the screen, nothing still for a second while music plays | PASS |
| Wallpaper: light at the outermost dots with everything set to spill over | under 35% of full, and nothing drawn outside |
| Wallpaper: every setting changes the picture; shape and screen react on their own | PASS |
| Every scene follows the speed of all and its own | PASS |
| Every scene as light (dots, blocks), and zoomed in and out in all styles, with music and in silence: never dark, no jump over a quarter of the window | PASS |
| Mix of wallpapers for a minute in every order and transition, with a change in the middle of another: never dark, no such jump | PASS |
| Terminal that reports the background 282a36, on `blend`: painted colours darker than that, of 1.5 million | none |
| The same on `terminal`, or if the terminal does not tell: painted backgrounds | none |
| Load of the wallpaper at 120x40 in `quality`, `balanced`, `performance`, `lightweight` | 8, 4, 6, 1% of one core |
| The same for `knot` in dots with zoom, one of the heaviest | 18, 11, 13, 3% |
| Pictures after making the drawing faster, against 370 from before | the same, but for rounding and, in the two fractals, under 1% of the cells |
| Keys while a speaker that has stopped answering is left | answered in 0.1 s; it was 3.3 s |
| Quitting, on PipeWire, without and with a simulated speaker | 0.03 s and 0.06 s; it was 0.27 s and 0.28 s |
| Every scene obeys every reactivity slider; all at 0 looks like silence | PASS |
| Mix: by time, once per gap, chosen scenes only, both orders; all transitions | PASS |
| Colours: contrast of at least 1.9 on black and 3 on white; background asked and obeyed | PASS |
| Interface with a speaker that starts 1.3 s late: bars against the real start of the sound | 69 ms late |
| Choosing a speaker, on PulseAudio and PipeWire: output switched, sound arrives, both volumes work | PASS |
| Two tracks of a pure tone through the interface to a speaker, on both services: streams opened, gaps, wrong samples | 1, none, none in 10 s |
| Music moved from speaker to computer and back while it plays, on both services | PASS |
| Old output back after quitting, `kill -9` and a closed terminal, on both services | PASS |
| Old output back when the holder itself gets SIGTERM, SIGHUP, SIGINT or SIGQUIT, and at the next start after SIGKILL, on both services | PASS |
| Sound of another program passed on to the chosen output only, and to none while a speaker has it, on both services | PASS |
| Interface on PipeWire: output chosen, unplugged, a simulated speaker and back, quit | PASS |
| Delay of system audio, where 1.8 s is right | 1.8 s, on both services |

Load of the whole program at 160x50, in percent of one core of the test machine:

| Scene | quality | balanced | performance | lightweight |
|---|---|---|---|---|
| `donut` | 6 | 3 | 6 | 2 |
| `mandelbrot` | 7 | 4 | 6 | 1 |

Defects found by these checks and fixed: `mandelbrot` went black deep down and `life` died out;
several scenes ignored some sliders; the delay counted silence that was no delay; the
temporary output had a new name each time, which WirePlumber would have remembered for ever.

A defect found on a real computer and fixed: an output left behind made every later start fail
with "timed out".

Not checked: a real Sonos, a Raspberry Pi 4, SSH, and real music.

## Evidence for this computer's output and the interface, 2026-12-28

Environment: Debian 13 container, x86_64, rustc 1.100.1, PulseAudio 17.0 and PipeWire 1.4.2,
outputs without hardware. Nobody has listened to it yet. CI has not run this revision.

| Check | Result |
|---|---|
| `cargo xtask verify --strict` | PASS, all 7 checks; 106 of 106 tests (104 in the package, 2 in `xtask`), and 2 more that need a real sound service |
| Audio received by a simulated service, FLAC and Opus | PASS: every byte equal to the decoded file |
| Pause, seek, change of output, volume, repeat, damaged file, service gone | PASS, `tests/output.rs` |
| 5 s with a pause, real services | PASS on both |
| Two tracks of 2 s on PipeWire, including the start | 4.25 s |
| One file of 2 s on an idle PulseAudio output without hardware | 3.95 s; `paplay` takes 3.96 s, so the wait is the output's |
| Recording system sound, after its connection code moved to `pulse` | PASS on both |
| Every screen and dialog at 56 window sizes from 1x1 to 300x60 | PASS: no crash |
| Interface by hand: play, pause, seek, volume, filter, outputs, quit, no sound service | worked; the terminal is restored |

To repeat the real-service checks: `cargo test --test output -- --ignored --nocapture`.

Defects found by these checks and fixed:

- Asking for the status often kept the player from ever looking after the output.
- Esc followed quickly by another key arrived as Alt with that key and was typed as text.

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
| CI on native x86_64 and ARM64 Ubuntu runners | PASS, all 7 checks on both, revision `b7cc9e1`, [run 52060920483](https://github.com/OwenWeis24/ad-hoc-tunes/actions/runs/52060920483) |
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
| CI on native x86_64 and ARM64 runners, revision `00ebc78` | PASS, [run 52046344885](https://github.com/OwenWeis24/ad-hoc-tunes/actions/runs/52046344885) |
| State-machine exploration | PASS, 122,453 histories |
| Mutation: remove the stale-session check | the exploration test fails, as it should |
| Release binary size, x86_64 | 352,096 bytes stripped; 4,576,000 with line tables |

## Not run

| Check | Why |
|---|---|
| Real Sonos: system sound: start, delay, stutter, long runs, 48 kHz, pause from the app | only the Director uses real speakers; not tried yet |
| Real Sonos: seek, position, track changes while playing files | not reported yet |
| Real Sonos: how evenly it tells its position, and the picture against the sound by eye and ear | needs the Director's speaker |
| Real Sonos: groups, stereo pairs, interruption, measured start delay | only one successful tone has been reported |
| Raspberry Pi 4: test suite, timing, CPU, memory | only the test tone has been reported from it. CI builds and tests on ARM64 Ubuntu, which says nothing about its timing, Raspberry Pi OS or real speakers |
| System sound with real sound hardware and its volume control | CI runners have none |
| Local output by ear: real sound hardware, its delay, gaps, Bluetooth | the test machine has none |
| Interface: other terminals, very large collections, Raspberry Pi 4 | not tried yet |
| Real Sonos chosen or changed from the interface | no speaker available for now |
| Windows: real Sonos with files or system sound, and the firewall for it | needs a speaker to play |
| Windows: by ear, Bluetooth, an output unplugged while in use, long runs | not tried |
| Windows 10, Windows on ARM | no such computer; Windows 10 is not supported |
| Sound on Windows and macOS in CI | the runners have none, so `tests/windows.rs` and `tests/macos.rs` stay manual |
| macOS: real Sonos with files or system sound, the firewall and the local network permission | only the Director uses real speakers |
| macOS: by ear, and above all whether the normal output is silent during a mute | no recording shows it |
| macOS: Bluetooth, headsets, an output unplugged while in use, long runs | not tried |
| macOS: adding Apple's Terminal to the permission by hand | not tried; the steps come from how macOS decides |
| macOS 14 and 15, and Intel Macs | no such computer |
| Microphone, Spotify account | no hardware or account, and no code yet |
| Latency, CPU and memory targets | only the recording cost above is measured; the rest needs real hardware |

## ARM64 under emulation

```sh
apt install gcc-aarch64-linux-gnu qemu-user qemu-user-binfmt
export QEMU_LD_PREFIX=/usr/aarch64-linux-gnu
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=qemu-aarch64
cargo test --locked --target aarch64-unknown-linux-gnu
```
