# ad-hoc-tunes

[![verify](https://github.com/OwenWeis24/ad-hoc-tunes/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/OwenWeis24/ad-hoc-tunes/actions/workflows/ci.yml)

ad-hoc-tunes is a terminal audio player for Linux, Windows and macOS. It plays local music files, routes system
audio to Sonos speakers over the local network, and renders audio-reactive visuals. It is a
single Rust binary that requires no account, cloud service or background daemon.

**Contents:** [Status](#status) · [Installation](#installation) · [Usage](#usage) ·
[Interface](#interface) · [Visualizer](#visualizer) · [Wallpaper](#wallpaper) ·
[Command reference](#command-reference) · [Behavior](#behavior) ·
[Network and security](#network-and-security) · [Troubleshooting](#troubleshooting) ·
[Development](#development)

## Status

Version 0.1.0 is in early development. Commands and options may change without notice.

| Capability | Tested against | Confirmed on hardware |
|---|---|---|
| Local playback | PipeWire, PulseAudio, Windows 11, macOS 26 | Windows 11 and a MacBook Air, measured |
| File streaming to Sonos | Simulated speaker | Playback and pause |
| System audio to Sonos, volume control | Simulated speaker, from Linux, Windows and macOS | Not yet |
| Terminal interface, visualizer, wallpaper | Automated rendering tests, terminal | Not applicable |

[Verification](docs/VERIFICATION.md) records the evidence and outstanding checks.

## Installation

| Component | Requirement |
|---|---|
| Operating system | 64-bit Linux, Windows 11 on x86_64, or macOS 14.2 or later on Apple silicon (tested on macOS 26 only). CI covers Ubuntu 24.04 on x86_64 and ARM64, and Windows Server 2025 and macOS 26 without sound |
| Audio on Linux | PipeWire with its PulseAudio service, or PulseAudio |
| Audio on Windows and macOS | Nothing to install. macOS asks for a [permission](#permission-on-macos) |
| Speakers (optional) | Sonos, reachable over IPv4 |
| Build tools | Git, [rustup](https://rustup.rs) and a C toolchain; on Windows the [Visual Studio C++ build tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/), on macOS the Command Line Tools |

On Ubuntu or Raspberry Pi OS, with rustup installed:

```sh
sudo apt update && sudo apt install -y build-essential git
git clone https://github.com/OwenWeis24/ad-hoc-tunes
cd ad-hoc-tunes
cargo install --locked --path .
```

On Windows, in PowerShell, with the build tools above installed:

```powershell
git clone https://github.com/OwenWeis24/ad-hoc-tunes
cd ad-hoc-tunes
cargo install --locked --path .
```

WSL is not needed.

On macOS, with rustup installed:

```sh
xcode-select --install   # once, if Git or the compiler is missing
git clone https://github.com/OwenWeis24/ad-hoc-tunes
cd ad-hoc-tunes
cargo install --locked --path .
```

Every command below is the same on all systems.

### Permission on macOS

Showing system audio or sending it to a speaker needs the permission to record it. Playing files
does not. macOS gives the permission to the terminal app, not to `ad-hoc-tunes`, and some
terminals, Apple's Terminal among them, cannot ask for it. Then allow it by hand:

1. Open System Settings > Privacy & Security > Screen & System Audio Recording.
2. Under *System Audio Recording Only*, add the terminal app with `+`.
3. Quit the terminal app and open it again.

Every program in that terminal may then record system audio. `ad-hoc-tunes` does not use the
microphone, but macOS may ask for it when the sound goes to an output that also has an input,
such as a headset. Refuse it if you like. Until the question is answered, the change of output waits.

rustup installs the compiler version pinned in [`rust-toolchain.toml`](rust-toolchain.toml).
To upgrade, run `git pull` and then `cargo install --locked --path .`.

## Usage

```sh
ad-hoc-tunes                                   # interface, showing system audio
ad-hoc-tunes ~/Music                           # interface, with a music folder
ad-hoc-tunes tui --on "Gallery"                # route system audio to a Sonos speaker
ad-hoc-tunes play --shuffle ~/Music            # command-line playback
ad-hoc-tunes visualize knot --style dots --zoom in
ad-hoc-tunes wallpaper --order random --every 20
```

## Interface

The main page shows the current output, volume and spectrum. Press `?` on any page for its
full key list.

| Key | Action |
|---|---|
| `o`, `Enter` | Select the output: a local device or a Sonos speaker |
| `+` `-` | Computer volume |
| `<` `>` | Sonos group volume |
| `Space`, `n`, `b` | Pause or resume, next track, previous track |
| `←` `→` | Seek 5 seconds |
| `f` | Open or close the music folder |
| `v`, `w` | Open the visualizer or the wallpaper |
| `d` | Show system audio while a track is playing |
| `q` | Quit |

In the music folder, `Enter` plays the selected track, `/` filters, `s` shuffles and `r`
repeats.

**Output selection**

While the interface is open, the sound of every program goes to the output selected here. On
Linux, they play into a virtual output named `ad-hoc-tunes`, which forwards it. On Windows,
they go on playing into the default output, which is muted while the sound belongs elsewhere. On
macOS, every program is muted instead, on all outputs:

- **Local device:** adds a delay of about 40 ms, on Windows and macOS only if it is not the
  default output. `+` `-` set the volume of this device.
- **Sonos speaker:** receives all system audio as one continuous stream, and the computer is
  silent.

The previous system output is restored on exit, including after a crash.

**Differences on Windows and macOS**

- The computer's volume has no effect on a Sonos speaker. Use `<` and `>`.
- On Windows, a program that was told to play on another output than the default one stays
  there. It is also sent to the speaker, and heard twice if that output is the one selected here.

Pause and seek are heard on a Sonos speaker after about two seconds, the length of the
stream's delay.

## Visualizer

The visualizer draws 25 scenes from the playing track or, when none is playing, from system
audio. It does not use the microphone or alter the sound.

| Category | Scenes |
|---|---|
| Water | `surf`, `ocean` |
| Physics | `black-hole`, `galaxies`, `pendulums`, `hydrogen`, `chladni` |
| 3D surfaces | `donut`, `knot`, `klein`, `sponge`, `gyroid` |
| 4D geometry | `tesseract`, `24-cell`, `600-cell`, `hopf` |
| Fractals and chaos | `mandelbrot`, `julia`, `attractor` |
| Signal | `ridges`, `scope` |
| Retro | `tunnel`, `fire`, `life`, `sunflower` |

| Key | Action |
|---|---|
| `←` `→` | Previous or next scene |
| `↑` `↓` | Speed of all scenes, 10 to 400% |
| `t`, `z`, `c` | Style (`ascii`, `dots`, `blocks`), zoom, palette |
| `m`, `e`, `x` | Toggle the mix, choose its scenes, add or remove the current scene |
| `[` `]`, `{` `}` | Reactivity of this scene, of all scenes |
| `r` | Render mode |
| `s` | All settings |

- **Mix:** changes the scene after a set time, on a gap in the audio, or on `←` `→`, with a
  configurable transition.
- **Reactivity:** notes, bass, beat and speed-up can be set globally and per scene. The two
  values multiply.
- **Sonos synchronization:** the picture is delayed by the measured latency of the speaker,
  which is checked about every 5 seconds while it plays. *Extra delay* in the settings corrects
  any remaining offset.

`ad-hoc-tunes visualize --list` prints all scenes, palettes and transitions.

## Wallpaper

The wallpaper is a continuous zoom through layers of particles that follow iterated maps such
as Hopalong, Clifford and De Jong. It provides six looks: `neon`, `mandala`, `nebula`, `warp`,
`lattice` and `calm`.

| Key | Action |
|---|---|
| `←` `→` | Previous or next look |
| `↑` `↓` | Zoom speed |
| `g`, `x` | New pattern, random look |
| `m`, `o`, `a` | Toggle the mix, set its order, add or remove the current look |
| `[` `]`, `{` `}` | Reactivity of the shape, of the screen |
| `y`, `c`, `t` | Symmetry, colors, style |
| `r`, `s` | Render mode, all settings |

With the mix order `random`, every wallpaper is newly generated. Any setting can also be given
as an option; `ad-hoc-tunes wallpaper --list` prints their names and ranges.

### Rendering

These settings apply to both the visualizer and the wallpaper.

| Render mode | Frame rate | Detail and colors |
|---|---|---|
| `balanced` (default) | 30 fps | Full |
| `quality` | 60 fps | Full |
| `performance` | 60 fps | Reduced |
| `lightweight` | 15 fps | Reduced; suited to slow computers and SSH |

- **Background:** `blend` mixes the glow into the terminal's color, `terminal` paints no
  background, and `black` paints black. Use `terminal` for transparent windows.
- **Terminal support:** on Linux and macOS, exact colors require `COLORTERM=truecolor`. The `dots` style requires a
  font with Braille characters.
- **Photosensitivity:** some visuals pulse with the beat. Set *Beat* to 0 to disable this.

## Command reference

| Command | Purpose |
|---|---|
| `[tui] [options] [path]...` | Open the interface. `tui` is required when an option comes first |
| `play [options] <path>...` | Play files and folders |
| `visualize [scene] [options]` | Open the visualizer |
| `wallpaper [look] [options]` | Open the wallpaper |
| `outputs` | List local outputs |
| `speakers [ip]` | List Sonos speakers. With one speaker's IP address, skip the search |
| `stream-system <speaker> [--port <port>] [--buffer <ms>]` | Stream system audio without the interface |
| `stream-tone <speaker> [seconds] [--port <port>]` | Play a 440 Hz test tone for 3 to 600 seconds |
| `test-tone <file.wav> [seconds]` | Write the test tone to a new file |
| `--help`, `--version` | Show usage or the version |

`<speaker>` is a room name or an IP address.

| Option for `tui` and `play` | Default | Description |
|---|---|---|
| `--on <output>` | System default | Local output or Sonos speaker |
| `--shuffle`, `--repeat` | Off | Random order; restart after the last track |
| `--volume <0-100>` | 100 | Playback volume, on local outputs only |
| `--port <port>` | 5901 | TCP port that serves audio to Sonos |

During `play`, type a command and press Enter: `p` (pause or resume), `n` (next), `b`
(previous), `+30` or `-10` (seek by seconds), `1:30` (go to a position), `v 50` (local volume),
`q` (quit), or nothing for the position. `stream-system` accepts `p`, `q` and an empty line.

Exit codes: 0 for success, 1 for failure, 2 for invalid arguments.

## Behavior

- **Formats:** MP3, FLAC, WAV, Ogg Vorbis, Opus, and M4A or AAC containing AAC-LC or ALAC, in
  mono or stereo. HE-AAC and DRM-protected files are not supported.
- **Sample rates:** rates above 48 kHz are reduced to 48 or 44.1 kHz. Sonos receives 16-bit
  audio.
- **Gapless playback:** consecutive tracks with the same sample rate play without a gap.
  `play --on <speaker>` streams each file separately and pauses between tracks.
- **Errors:** unplayable files are reported and skipped. Damaged sections become silence.
- **Speaker groups:** playback and volume apply to the speaker's whole group. Audio already
  playing on it is replaced and not restored.
- **`stream-system`:** leaves the computer's own output audible and trails it by at least the
  buffer, 500 ms by default. If the audio is interrupted, increase it, for example
  `--buffer 2000`.
- **Settings:** stored in `~/.config/ad-hoc-tunes/`, on Windows in `%APPDATA%\ad-hoc-tunes\`. Command-line options apply to one session
  unless a setting is then changed in the interface, which saves all of them.

## Network and security

Sonos speakers connect back to the host to fetch audio. A host firewall must allow this
inbound traffic from them:

| Protocol | Port | Purpose |
|---|---|---|
| TCP | 5901, or the value of `--port` | Audio stream |
| UDP | 5901 | Speaker search replies |

On Windows, allow `ad-hoc-tunes.exe` for private networks when the firewall asks, and set the
network to private. If it does not ask, run this in PowerShell as administrator:

```powershell
New-NetFirewallRule -DisplayName ad-hoc-tunes -Direction Inbound -Action Allow -Profile Private -Program "$env:USERPROFILE\.cargo\bin\ad-hoc-tunes.exe"
```

On macOS, allow incoming connections if the firewall asks, and allow the terminal app under
System Settings > Privacy & Security > Local Network.

Audio and control traffic is unencrypted HTTP, so use the program only on a trusted network.
The audio server runs only while streaming, on a randomly named path, and answers only the
group's coordinating speaker. The program has no telemetry and stores no credentials.

## Troubleshooting

| Symptom | Action |
|---|---|
| No PipeWire or PulseAudio service found | Run as the logged-in desktop user, without `sudo` |
| This computer has no output | Plug one in, or enable one in the sound settings of the system |
| `allow this terminal app in System Settings` | See [Permission on macOS](#permission-on-macos) |
| Search: requests sent, 0 replies | Use the speakers' network, check the firewall, or run `speakers <ip>` |
| Search: local network not listed | Check the network connection and any VPN |
| `cannot listen on ...:5901` | Stop the other program using the port, or add `--port 5902` |
| `accepted ... but never connected` | Allow the TCP port in the host firewall |

The Sonos app shows speaker addresses on the system's "About" page.

## Development

```sh
cargo install --locked cargo-deny@0.22.3   # once, for the dependency audit
cargo xtask verify --strict
```

This runs the formatting, module boundary, lint, test, release build and dependency
checks, type-checks the other systems, and writes the results to `target/verify/report.json`.

- [Architecture](docs/ARCHITECTURE.md): modules, data flow and invariants
- [Decisions](docs/DECISIONS.md): technical decisions and open questions
- [Verification](docs/VERIFICATION.md): capabilities, evidence and outstanding checks

## License

No license has been selected. No permission to use, modify or redistribute this software is
granted beyond GitHub's terms of service.
