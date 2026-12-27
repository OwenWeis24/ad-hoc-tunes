# ad-hoc-tunes

A Linux-first music TUI, written in Rust, that will play Spotify, local files
and system audio to local devices and to Sonos/UPnP speakers.

**Status: early.** The binary can list Sonos speakers and play a test tone on one
you choose. It cannot play music or show an interface yet, and streaming has only
been tested against a simulated speaker. The capability table in
[docs/VERIFICATION.md](docs/VERIFICATION.md) is the current truth.

## Build and run

Needs [rustup](https://rustup.rs) and a C linker (`apt install build-essential`).
`rust-toolchain.toml` selects the compiler. No system audio libraries are needed yet.

```sh
cargo build --release --locked
./target/release/ad-hoc-tunes test-tone /tmp/tone.wav 2
```

`test-tone` refuses to overwrite an existing file. Exit codes: 0 success,
1 failure, 2 wrong arguments.

## Sonos speakers

```sh
ad-hoc-tunes speakers                    # search, then list IP addresses and names
ad-hoc-tunes speakers 192.0.2.202        # no search: ask one speaker for all of them
ad-hoc-tunes stream-tone Gallery         # 10 seconds of tone, by name
ad-hoc-tunes stream-tone 192.0.2.202 30  # 30 seconds, by IP address
```

`stream-tone` replaces what the speaker is playing and does not restore it. It
leaves the volume alone, so check that first. A grouped speaker plays on its whole
group. Ctrl-C ends the program without telling the speaker to stop; it runs out of
audio on its own.

The speaker connects back to this machine. A firewall must allow, from the speaker:

| Port | For |
|---|---|
| TCP 5901, or `--port` | the audio stream |
| UDP 5901 | search replies; not needed when you type an IP address |

If another program holds UDP 5901, the search uses a random port instead.

### Testing from WSL2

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

### When the search finds nothing

`speakers <ip>` with an address from the Sonos app skips the search, and one speaker
lists all the others. An empty search prints one line per network it tried:

| What you see | Likely cause |
|---|---|
| Only a `172.16.x.x` to `172.31.x.x` address, in WSL | still on NAT: `.wslconfig` was not picked up, or WSL was not restarted |
| Your LAN address, requests sent, 0 replies | replies blocked by a firewall, or the router or Wi-Fi does not pass multicast |
| Your LAN address, `failed: ...` | the system refused the request; the reason follows |
| Your LAN is not listed | the PC is on another network, or a VPN has taken over |
| `speakers <ip>` gives no answer | wrong address, another network or a VPN |
| "accepted ... but never connected" | the way back is blocked: mirrored mode or the TCP rule |

To see whether the Windows rules exist, in PowerShell as administrator:
`Get-NetFirewallHyperVRule -Name AdHocTunes*`. People report mixed results with
multicast in mirrored mode ([discussion](https://github.com/microsoft/WSL/discussions/10614)),
and one found that other Windows firewall policy overrode the WSL setting. If the
rules are present and the search still finds nothing, use an IP address.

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
