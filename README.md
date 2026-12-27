# ad-hoc-tunes

A Linux-first music TUI, written in Rust, that will play Spotify, local files
and system audio to local devices and to Sonos/UPnP speakers.

**Status: early.** The binary can list Sonos speakers and play a test tone on one
you choose. It cannot play music or show an interface yet, and streaming has only
been tested against a simulated speaker. The capability table in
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

## Testing from WSL2 instead

These steps follow Microsoft's
[WSL networking page](https://learn.microsoft.com/en-us/windows/wsl/networking) and
have not been tried on a real Windows machine yet.

WSL's default NAT network hides it from the speaker. Listing by IP address should
work there, but streaming should not. Mirrored networking needs Windows 11 22H2 or newer:

1. In `%UserProfile%\.wslconfig` on Windows, add:

   ```ini
   [wsl2]
   networkingMode=mirrored
   ```

2. In PowerShell as administrator, allow the two ports into WSL, then restart it.
   `wsl --shutdown` closes everything running in WSL.

   ```powershell
   New-NetFirewallHyperVRule -Name AdHocTunesTcp -DisplayName "ad-hoc-tunes stream" -Direction Inbound -VMCreatorId '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}' -Protocol TCP -LocalPorts 5901
   New-NetFirewallHyperVRule -Name AdHocTunesUdp -DisplayName "ad-hoc-tunes search" -Direction Inbound -VMCreatorId '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}' -Protocol UDP -LocalPorts 5901
   wsl --shutdown
   ```

3. In WSL, `wslinfo --networking-mode` should print `mirrored`, and `ip -4 addr`
   should show the PC's own LAN address.

To undo: remove the line from `.wslconfig` and run
`Remove-NetFirewallHyperVRule -Name AdHocTunesTcp` and the same for `AdHocTunesUdp`.

A search that lists only a `172.16.x.x` to `172.31.x.x` address means WSL is still on
NAT. People report mixed results with multicast in mirrored mode
([discussion](https://github.com/microsoft/WSL/discussions/10614)), and one found that
other Windows firewall policy overrode the WSL setting.
`Get-NetFirewallHyperVRule -Name AdHocTunes*` shows whether the two rules exist.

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
