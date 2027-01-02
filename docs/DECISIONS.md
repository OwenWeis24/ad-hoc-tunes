# Decisions

Facts below were checked on 2026-12-27, those of decisions 13 to 15 on 2026-12-28 and of 16
on 2026-12-29, and of 20 on 2027-01-01.

"The Director" is the owner of the project, who sets its requirements and tests it on real
speakers.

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
Decision 12 replaces the plan to use `pipewire`, and decision 13 the plan to use `cpal`.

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

## 11. Typed commands stay next to the interface

`play` reads lines from standard input. They were meant to give way to the interface, but
both stay: lines work in scripts, over poor connections and without a real terminal.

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

## 13. Local playback through PulseAudio's protocol too

| Option | Why or why not |
|---|---|
| `pulseaudio` 0.3.2 | Chosen. Already here for recording, so nothing new to build or audit, and no system library. It lists outputs, follows the default one and says what is being heard |
| `cpal` 0.18.2 | Works without a sound service, but binds the ALSA library, and its callback would need the ring and a resampler |

The price: a system with bare ALSA and no sound service cannot play. Desktop systems have one.

The volume is ours, on the samples. Changing the stream's volume in the service can, with
PulseAudio's "flat volumes", also raise the volume of the whole computer.

PipeWire plays on the default output if a named one does not exist, and PulseAudio refuses.
The command line therefore looks the name up first.

## 14. The interface: `ratatui` 0.30.2 with `crossterm`

It is the usual library, MIT, and can draw into memory for tests. Only the `crossterm`
feature is on. It brings `foldhash` (Zlib), which `deny.toml` allows for that crate only.
Its own output to the terminal is not used, but about 200 lines of ours in `tui/screen.rs`: it
wrote every picture in up to a hundred pieces and repeated colours that had not changed.
The Fourier transform for the spectrum is ours, about 35 lines, because it needs one size only.

Playing "on" something is an option, `--on`, because this computer is now the usual place.
`play <speaker> <file>...` still works: a first argument that is no file is taken as a speaker.

## 15. Tracks of one sample rate share a stream on this computer

Tracks of the same rate are joined in one stream, by handing the next one to the running
output. Other rates would need resampling for the computer's sake alone, so they start a new
stream after a short gap.

## 16. The visualizer: our own, in ASCII

The names are the same in the interface, the command line and the code: the *visualizer* shows
a *scene* in a *palette*, and its *source* is *music* or *system audio*, everything that the
computer plays.

The source follows the situation instead of asking: opening the visualizer always shows
something, and starting a track returns to music.

Only characters from space to `~` are used, as a matter of style; it also works in every
terminal and font. No library was added: the shapes need a few dozen lines of geometry.
`rustix` is there to wait for the terminal's answer about its background with a time limit; it
was already in the program through `ratatui`.

The delay of a speaker is measured from its own reports and not with a microphone: that needs
no hardware and no permission. What it cannot see is the time between the report and the ear,
so there is a correction by hand.

The delay is checked about every 5 seconds while streaming. Measuring it from nothing each time
would cost five questions and give a slightly different answer each time; asking at the edges of
the last answer costs two and changes nothing while it is still right. Averaging was not needed:
each answer gives firm limits, however long it took.

The Mandelbrot dive turns round at a zoom of about 440,000. Further down, the view fills with
a small copy of the set, which is black, or needs too many steps for every cell.

The scenes that follow a law of physics calculate it instead of imitating how it looks. That was
not more code than an imitation, and it gives tests something to check: the bending of light, the
energy of a pendulum, the shape of an orbital. A breaking wave is the exception. Simulating one
takes a fluid solver, which is far too slow here, so `surf` is a drawn shape. New scenes stand at
the end of the list, so that the order people know stays as it is.

## 17. The computer plays into `ad-hoc-tunes`, which passes it on

Recording the normal output would leave the computer playing along, a second or two ahead of
the speaker. Muting it is no way out: with software volume the recording goes silent as well.
A null output works on both sound services.

The cost is that something in the user's session must be undone. That is why a separate
process does it, and why it reacts to a closed pipe and not to a message.

This is so for outputs of this computer as well: the interface is the one place to choose where
the sound goes, and closing it always puts everything back. Before, choosing one changed the
system's default for good. The price is a delay of some 40 ms, and that new devices are not
chosen by themselves while the interface is open. On this computer, `+` and `-` set the volume of
the device that is heard, and our own output is kept at 100%.

The interface may change the volume of a speaker, in steps of 2 and only by a key that is for
nothing else. The command line still never does.

## 18. In the interface, everything reaches a speaker as system audio

Sending files directly keeps their exact samples and lets the speaker pause at once. But it
means another stream for every track, seconds of silence at each change, and a switch between
two kinds of playback. One stream that never stops is worth more. The price: files are
converted to 48 kHz, the computer's volume applies, and every key is heard some two seconds late.

## 19. The wallpaper is not a scene

It has its own settings file, its own colours and finer characters than ASCII, and the mix never
shows it. As a scene it would have needed an exception from most rules for scenes. It shares the
sound analysis and the delay for speakers with the visualizer.

## 20. Windows through WASAPI, with the same structure

| Option | Why or why not |
|---|---|
| `wasapi` 0.29.0 | Chosen. Safe Rust around the system's own interface, MIT. Plays, and records what programs play |
| `cpal` 0.18.2 | Records an output only as loud as it is set, see below, and would be a second way beside the one for Linux |
| A virtual sound driver | What the null output is on Linux. Needs a signed driver and an installer |
| WSL | Not native, and cannot record what Windows plays |

`windows` 0.101.0, which `wasapi` uses anyway, is there for the volume and mute of an output.
These are five short calls and the only unsafe code; the lint forbids it everywhere else.

**Recording programs, not an output.** Windows can record an output, but measured with a tone of
0.002 on one computer, a monitor was recorded as loud as it was set:

| Recording of | Volume 100% | 50% | 10% | 0% | Muted |
|---|---|---|---|---|---|
| Monitor over HDMI, volume done in software | 0.002 | 0.0006 | 0.00004 | 0 | as unmuted |
| All programs but one, playing on that monitor | 0.002 | 0.002 | 0.002 | 0.002 | 0.002 |

So the detour can mute the output, which decision 17 had to rule out for Linux. The price:

- Microsoft documents it from Windows build 20348, so Windows 10 is not supported. Nothing was
  tried there.
- It covers programs on every output, not only on the default one. One that plays directly on
  the output to which the sound is passed on is heard twice.
- The computer's volume does not reach a speaker, so the interface says to use the speaker's.

The recording leaves out one process. When there is none to leave out, it is given a number
that no process has, which Windows accepts.

The two clocks of `hold-output` are not aligned: when more than 100 ms wait, the oldest are
dropped.

## 21. macOS through CoreAudio's process taps

| Option | Why or why not |
|---|---|
| `coreaudio` 1.0.0 | Chosen. Safe Rust around the system's own interface, MIT, so no unsafe code of ours. Plays, and records what programs play |
| `cpal` 0.18.2 | As for Windows: a second way beside the others, and no way to mute what is recorded |
| A virtual sound driver such as BlackHole | What the null output is on Linux. Needs an installer and administrator rights |
| ScreenCaptureKit | Also records, but cannot mute the programs, and asks for the permission to see the screen |

A tap records programs before the volume, can leave out one process, and can mute what it
records. That is what decision 20 found on Windows, so both systems share most of the code. The
mute ends with the process, which makes this detour the simplest of the three. The price:

- Taps exist from macOS 14.2.
- The user must permit it, for the terminal app. macOS gives silence and not an error without
  the permission, so the program has to test for it.
- The computer's volume does not reach a speaker, as on Windows.
- An output that also has an input can make macOS ask for the microphone, because the output unit
  opens the whole device. Opening waits for the answer. It happens before anything is muted
  for the new output. Our unit already has its input switched off; nothing else was tried.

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
