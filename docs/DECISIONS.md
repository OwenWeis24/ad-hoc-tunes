# Decisions

Facts below were checked on 2026-12-27.

## 1. One package plus `xtask`

One package with enforced module rules. It stays one package until a
split has a measured benefit. `xtask` is separate so that verification code never
enters the shipped binary.

## 2. Effects instead of I/O in `control`

`control` returns effects and never performs them, so every transition can be
tested exhaustively without devices. The alternative, an async owner task that
calls the engines directly, hides ordering bugs in timing.

## 3. `rtrb` for the audio ring

The first runtime dependency (MIT or Apache-2.0, no dependencies of its own). It
is a wait-free single-producer, single-consumer ring. Writing our own would need
`unsafe`, which is denied in this workspace. `ringbuf` has more features than we use.

## 4. Dependencies arrive with the code that needs them

Versions current when checked: ratatui 0.30.2, cpal 0.18.2, symphonia 0.6.1,
pipewire 0.10.1, librespot 0.8.0, tokio 1.55.0. They are recorded here, not
added to `Cargo.toml`, because unused dependencies cost build time and audit work.
cpal will need the ALSA system library. Decision 12 replaces the plan to use `pipewire`.

## 5. Reference projects

| Project | Revision read | Licence |
|---|---|---|
| Spotatui 0.50.0 | `5a253963` | MIT |
| SWYH-RS 1.21.3 | `6a131b89` | MIT |
| librespot 0.8.0 | `15e02e86` | MIT |

No code has been copied from them.

The Director saw SWYH-RS 1.12.0 miss reachable speakers in a dry run with no
player named. The cause is still visible in the 1.21.3 source. `src/bin/swyh-rs-cli.rs` waits for discovery only
when a player was given or remembered from an earlier run; otherwise a dry run
exits without waiting. This was read in the source, not reproduced.

## 6. Sonos: where the design comes from

| Part | Source |
|---|---|
| Search, HTTP WAV, then explicit `SetAVTransportURI` and `Play`; coordinator targeting | The Director's requirements, section 5 (not in this repository) |
| Plain `http://` URL with empty metadata | A real Sonos played this way through SoCo-CLI `play_uri` |
| Search never depends on a chosen player | The SWYH-RS defect in decision 5 |
| `GetZoneGroupState`, `Coordinator`, `Invisible`, `Satellite` | [SoCo](https://soco.readthedocs.io/en/v0.19/_modules/soco/core.html) and [sonor](https://docs.rs/crate/sonor/latest/source/src/speaker.rs), read as references |
| Separate levels of delivery evidence | Our own |

No code was copied. Range requests were first left out; decision 10 adds them.

## 7. Network dependencies

| Crate | Why | Alternative |
|---|---|---|
| `ureq` 3.6.1, no default features | Bounded, time-limited HTTP to devices we do not trust | Hand-written client: chunked replies and total deadlines are easy to get wrong |
| `roxmltree` 0.21.3 | XML with document type declarations refused | Text search: breaks on escaping and nesting |
| `if-addrs` 0.16.0 | Interface list, over libc `getifaddrs` | Would need `unsafe`, which is denied |

With their own dependencies that is 14 more crates. The server side is small
enough to write on `std::net`. No async runtime: a search or a stream needs only a
few threads. Revisit when Spotify, which needs tokio, arrives.

`socket2` was not needed: on Linux, binding to an interface's address also sends
multicast out of that interface.

## 8. One fixed port, 5901

Search replies (UDP) and the stream (TCP) use the same known number so that a
firewall can allow them. A stateful firewall does not recognise a unicast reply to
a multicast search, so a random port would need a much wider rule. It is also the
port SWYH-RS used in the Director's setup, so the two cannot stream at once without `--port`.

## 9. Decoders: Symphonia, and symphonia-opus

| Crate | Why | Alternative |
|---|---|---|
| `symphonia` 0.6.1, chosen formats only | Pure Rust, reads all required formats but Opus, exact seeking | One crate per format: five interfaces to keep alike |
| `symphonia-opus` 0.1.3 | No unsafe code; its authors report passing all the IETF test vectors | `libopus` is C, which the pure Rust rule excludes |

Both are MPL-2.0. That covers changes to their own files, not our code, so `deny.toml`
allows it for these crates only. `symphonia-opus` is new and little used: we have checked
it on one file from an independent encoder, not on the IETF vectors. Symphonia's SIMD
option would add `rustfft`; without it, decoding is far faster than real time already.

Not supported: HE-AAC, more than two channels, DRM, and rates that are not a whole
multiple of one Sonos accepts. The rate filter is ours because only whole factors are
needed, which takes about 40 lines; a general resampler would be another dependency.

16-bit output is now `sample * 32768`, limited to the 16-bit range. The earlier factor
32767 changed loud samples of 16-bit files by one step. 24-bit files are rounded without dither.

## 10. One WAV stream per track, with byte ranges

Sonos can read some of these formats itself, but decoding here gives one path for every
format and will feed the spectrum later. WAV of known length is the form that the Director
has heard working. [Sonos's documentation](https://docs.sonos.com/docs/streaming-basics)
says that players ask for part of a file after a pause and need a `206` answer, so the
server gives one.

A seek starts a new stream instead of using the speaker's own `Seek`. It relies only on
the two commands already seen to work. The price is a short silence.

Tracks have a gap between them of up to the poll interval (0.5 s) plus the speaker's start.
Sonos's `SetNextAVTransportURI`, or one stream for the whole queue, could remove it.
That needs a real speaker to try and is not done.

## 11. Typed commands before the interface

`play` reads lines from standard input. Single keys would need a terminal library, which
arrives with the interface that will replace this. Lines also make it easy to test and script.

## 12. System sound through PulseAudio's protocol

| Option | Why or why not |
|---|---|
| `pulseaudio` 0.3.2 | Chosen. Pure Rust, no system library, and one path for PipeWire and PulseAudio. Only its message formats are used, not its async client |
| `pipewire` 0.10.1 | Binds the C library, needs its headers to build, and leaves out PulseAudio systems |
| `pipewire-native` 0.2.0 | Pure Rust, but PipeWire only and very new |
| `cpal` 0.18.2 | Binds ALSA, and choosing an output's monitor is awkward |

It adds 18 packages to `Cargo.lock` with `socket2`, all MIT or Apache-2.0, because the crate always includes its
async client. Writing the few messages ourselves would avoid them, at the price of
maintaining a protocol against two servers.

`socket2` 0.6.7 is there for one call: the size of the send buffer, which `std` cannot set.

Live audio is a WAV of the greatest possible length with a normal `Content-Length`, because
that is closest to what has worked on the Director's Sonos. SWYH-RS offers this and also
chunked transfer, and its users report success with both. If a real speaker rejects ours,
chunked transfer is the next thing to try.

The half-second default buffer is the value one SWYH-RS user reports as free of stutter
([wiki](https://github.com/dheijl/swyh-rs/wiki)). It has not been tuned on real hardware.

## Open: native Spotify playback

librespot's README warns that Spotify no longer gives audio keys to accounts
created after an apparent cutoff date. Playback then fails with
`audio key error 0 1`, and no workaround is known. Whether the Director's account is
affected is unknown.

Spotatui's answer for those accounts is Soloist, Spotify's own headless player
(Linux x86_64 and arm64, Premium, personal API key). It is a separate proprietary
program, which conflicts with the "no required external process" and pure Rust
rules. It is also unknown whether its samples could reach our Sonos output or spectrum.

Recommendation: test the account with librespot before milestone 4 is designed.
If it works, use librespot. If not, support Spotify through Connect devices only,
which means no Spotify spectrum from PCM and no Spotify through our own Sonos stream,
unless the Director approves Soloist as an optional exception.

## Open: Spotify Web API access

Spotify's February 2026 changes for ordinary developer apps removed or renamed
many endpoints and cut search to 10 results per request. December 2026 restored some.
rspotify 0.16.1 has not been checked against the current endpoints. Check it
before choosing it.

## Open: licence

No licence is chosen. The package sets `publish = false` and declares none.
