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

The only runtime dependency (MIT or Apache-2.0, no dependencies of its own). It
is a wait-free single-producer, single-consumer ring. Writing our own would need
`unsafe`, which is denied in this workspace. `ringbuf` has more features than we use.

## 4. Dependencies arrive with the code that needs them

Versions current when checked: ratatui 0.30.2, cpal 0.18.2, symphonia 0.6.1,
pipewire 0.10.1, librespot 0.8.0, tokio 1.55.0. They are recorded here, not
added to `Cargo.toml`, because unused dependencies cost build time and audit work.
cpal and pipewire will need the ALSA and PipeWire system libraries.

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

No code was copied. SWYH-RS answers range requests; we send the whole resource,
which HTTP allows. Revisit that if a real speaker objects.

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
