# ad-hoc-tunes

A Linux-first music TUI, written in Rust, that will play Spotify, local files
and system audio to local devices and to Sonos/UPnP speakers.

**Status: early.** The binary can list Sonos speakers and play a test tone on one
you choose; that has been heard on a real Sonos from a Raspberry Pi 4. It cannot play
music or show an interface yet. The capability table in
[docs/VERIFICATION.md](docs/VERIFICATION.md) is the current truth.

## Test on a Raspberry Pi 4

The main test path. It needs 64-bit Raspberry Pi OS, on the same network as the
speakers. You do not need to know a speaker's IP address.

1. Check that the system is 64-bit. This must print `arm64`:

   ```sh
   dpkg --print-architecture
   ```

   `uname -m` is not enough: a 32-bit system can run a 64-bit kernel.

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

5. Check the speaker's volume, then play 10 seconds of tone using a name from that list:

   ```sh
   ./target/release/ad-hoc-tunes stream-tone "Gallery"
   ```

To update later: `git pull && cargo build --release --locked`.

## Commands

```sh
ad-hoc-tunes speakers                    # search, then list IP addresses and names
ad-hoc-tunes speakers <ip>               # no search: ask one speaker for all of them
ad-hoc-tunes stream-tone <name> [secs]   # 3 to 600 seconds of tone, default 10
ad-hoc-tunes stream-tone <ip> [secs]     # the same, without a search
ad-hoc-tunes test-tone /tmp/tone.wav 2   # write the tone to a file instead
```

`stream-tone` replaces what the speaker is playing and does not restore it. It
leaves the volume alone. A grouped speaker plays on its whole group. Ctrl-C ends the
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
