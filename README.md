# ad-hoc-tunes

A Linux-first music TUI, written in Rust, that will play Spotify, local files
and system audio to local devices and to Sonos/UPnP speakers.

**Status: early.** The binary can list Sonos speakers, play your own music files on one
you choose, and send it everything the computer plays. Files, with a pause of several
minutes, have worked on a real Sonos; system sound has only been tested against a
simulated one. There is no Spotify and no full interface yet. The capability table in
[docs/VERIFICATION.md](docs/VERIFICATION.md) is the current truth.

## Install on Ubuntu or Raspberry Pi OS

It needs a 64-bit system on the same network as the speakers. You do not need to know
a speaker's IP address.

1. Check that the system is 64-bit. This must print `amd64` (PC) or `arm64` (Raspberry Pi):

   ```sh
   dpkg --print-architecture
   ```

2. Install the build tools and [rustup](https://rustup.rs):

   ```sh
   sudo apt update && sudo apt install -y build-essential git curl
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   . "$HOME/.cargo/env"
   ```

3. Download and build. The first build also downloads the compiler version that
   `rust-toolchain.toml` names:

   ```sh
   git clone https://github.com/OwenWeis24/ad-hoc-tunes
   cd ad-hoc-tunes
   cargo build --release --locked
   ```

4. Find the speakers. This lists each one's IP address and room name:

   ```sh
   ./target/release/ad-hoc-tunes speakers
   ```

5. Check the speaker's volume, then play a file or a folder using a name from that list:

   ```sh
   ./target/release/ad-hoc-tunes play "Gallery" ~/Music
   ```

   If that fails, `stream-tone "Gallery"` plays a test tone without any music file.

To update later: `git pull && cargo build --release --locked`.

## Play music

```sh
ad-hoc-tunes play <name-or-ip> [--port <port>] <file-or-folder>...
```

It plays MP3, FLAC, WAV, Ogg Vorbis, Opus and M4A or AAC (AAC-LC and ALAC), mono or
stereo. A folder stands for all the music inside it, in order of path and number. Rates
above 48 kHz are lowered to 48 or 44.1 kHz, and everything is sent as 16-bit, so 24-bit
files lose their extra depth.

While it plays, type a command and press Enter:

| Type | To |
|---|---|
| `p` | pause or resume |
| `n` | play the next track |
| `b` | go to the start of the track, or to the previous one in its first 3 seconds |
| `+30`, `-10` | move by that many seconds |
| `1:30` | go to that time |
| nothing | see the position |
| `q` | stop and quit |

Pausing in the Sonos app works too. There is a short gap between tracks. A file that
cannot be played is named and skipped. Damaged parts of a file become silence and are
reported.

## Play everything the computer plays

```sh
ad-hoc-tunes stream-system <name-or-ip> [--port <port>] [--buffer <ms>]
```

This sends the sound of the default output, from every program, to the speaker until you
quit. It needs PipeWire or PulseAudio, which the desktop versions of Ubuntu and Raspberry Pi OS have. Run
it as the user who is logged in to the desktop, without `sudo`. If you pick another
output in the sound settings, it follows.

| Type | To |
|---|---|
| `p` | pause or resume; resuming continues with what plays at that moment |
| nothing | see whether it is streaming and whether the computer makes any sound |
| `q` | stop and quit |

The speaker runs behind the computer by at least the buffer, half a second unless you
choose another, so it does not suit video or games. If the sound breaks up, try
`--buffer 2000`.

The computer's own speakers keep playing too, and muting them can also silence the stream.
To hear only the Sonos, make an output that leads nowhere before you start:

```sh
pactl load-module module-null-sink sink_name=sonos
pactl set-default-sink sonos
```

To go back, run `pactl unload-module module-null-sink`, or log out and in again.

If the speaker is stopped in the Sonos app, the program waits for `p`. If something else is
started on it, the program ends.

## Other commands

```sh
ad-hoc-tunes speakers                    # search, then list IP addresses and names
ad-hoc-tunes speakers <ip>               # no search: ask one speaker for all of them
ad-hoc-tunes stream-tone <name> [secs]   # 3 to 600 seconds of tone, default 10
ad-hoc-tunes stream-tone <ip> [secs]     # the same, without a search
ad-hoc-tunes test-tone /tmp/tone.wav 2   # write the tone to a file instead
```

`play`, `stream-system` and `stream-tone` replace what the speaker is playing and do not restore it. They
leave the volume alone. A grouped speaker plays on its whole group. Ctrl-C ends the
program without telling the speaker to stop; it runs out of audio on its own.

`test-tone` refuses to overwrite an existing file. Exit codes: 0 success, 1 failure,
2 wrong arguments.

## When it does not work

The speaker connects back to this machine. If you have set up a firewall, it must
allow, from the speaker, TCP 5901 (or `--port`) for the audio and UDP 5901 for search
replies. If another program holds UDP 5901, the search uses a random port instead.

An empty search prints one line per network it tried:

| What you see | Likely cause |
|---|---|
| Your LAN address, requests sent, 0 replies | the speakers are on another network, such as a guest Wi-Fi; a firewall blocks replies; or the router or Wi-Fi does not pass multicast |
| `failed: ...` | the system refused the request; the reason follows |
| Your LAN is not listed | not connected to it, or a VPN has taken over |
| `cannot listen on ...:5901` | another program uses the port, such as SWYH-RS or a VNC desktop: stop it or add `--port 5902` |
| "accepted ... but never connected" | something blocks the speaker's connection to this machine |

If the search keeps failing, `speakers <ip>` skips it, and one speaker lists all the
others. The Sonos app shows an address under the system's "About" page.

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
