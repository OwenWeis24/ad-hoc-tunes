# Architecture

## Modules that exist

One package (library plus a thin binary) and one development tool, `xtask`.

| Module | Owns | May depend on |
|---|---|---|
| `domain` | Sources, destinations, valid routes, session numbers, sample rate | nothing |
| `audio` | Stereo frames, the bounded ring, rate reduction, signal generation, spectrum | `domain` |
| `control` | Playback state and queue order; turns commands and events into effects | `domain` |
| `stream` | WAV framing, the HTTP server, pacing of live audio, evidence that a receiver is taking the stream | `audio`, `domain` |
| `discovery` | SSDP search; yields addresses only | nothing |
| `sonos` | Players, groups, SOAP transport control | `discovery`, `stream`, `domain` |
| `media` | Finding files, tags, decoding from any position | `audio`, `domain` |
| `pulse` | The connection to PipeWire or PulseAudio that `capture` and `output` share | `audio` |
| `winaudio` | The same for WASAPI on Windows, shared by `capture`, `output` and `detour`; the only unsafe code | `audio`, `domain` |
| `macaudio` | The same for CoreAudio on macOS, with the same functions as `winaudio` | `audio`, `domain` |
| `capture` | Recording what the computer plays into the ring | `pulse`, `winaudio` or `macaudio`, `audio`, `domain` |
| `output` | Playing on this computer; what is being heard now; the list of outputs | `pulse`, `winaudio` or `macaudio`, `audio`, `domain` |
| `cast` | One stream on one Sonos group: start, pause, resume, evidence, clean stop | `sonos`, `stream` |
| `player` | Runs `control` for local files, on `output` or `cast`: executes its effects, polls, reports | `cast`, `output`, `control`, `media`, `stream`, `audio`, `domain` |
| `system_stream` | Connects `capture` to `cast`; pause, status, restarts | `capture`, `cast`, `stream`, `audio`, `domain` |
| `tone_stream` | The network slice behind `stream-tone` | `cast`, `stream`, `test_tone`, `audio`, `domain` |
| `test_tone` | The end-to-end slice behind `test-tone` | `stream`, `audio`, `domain` |
| `visual` | The visualizer: `Ear` turns samples into bands, level and beat; 25 scenes draw them on an ASCII `Canvas`; palettes, settings, transitions and the mix | `audio`, `domain` |
| `detour` | Where the sound of every program goes while the interface is open, and the way back | `pulse`, `winaudio` or `macaudio`, `audio`, `domain` |
| `wallpaper` | The wallpaper: `orbits` (formulas), `settings` (one table), and the layers, light and glow | `visual` |
| `config` | The settings files, and the delay that `stream-system` tells the visualizer | `visual`, `wallpaper` |
| `tui` | The full-screen interface: `app` (state and keys), `view` (drawing), `background` (light or dark), `mixer` (volumes), `mod` (threads) | `config`, `detour`, `system_stream`, `visual`, `wallpaper`, `player`, `capture`, `output`, `cast`, `sonos`, `discovery`, `media`, `audio`, `domain` |
| `main` | The command line and exit codes | all |

`cargo xtask verify` enforces the last column, bans file, network, lock and print
use in `audio`, and rejects any module that has no rule
(`xtask/src/boundaries.rs`). The check reads text, not parsed Rust, so it stops
mistakes rather than determined evasion.

## Three systems

`capture`, `output` and `detour` each hold what is the same everywhere, and a module `system`
from the folder of the same name. All have the same functions, so no caller asks which system
it is:

| | Linux | Windows | macOS |
|---|---|---|---|
| `capture` | `pulse.rs` | `mixed.rs` | `mixed.rs` |
| `output` | `pulse.rs` | `polled.rs` | `polled.rs` |
| `detour` | `pulse.rs` | `windows.rs` | `macos.rs` |

Windows and macOS also share `detour/passing.rs`, which plays a recording on another output, and
Linux and macOS share `detour/unix.rs`, for the signals. A few lines elsewhere ask for the system.
On macOS, only `config` does: the delay file is in the user's temporary folder.

| Where | On Windows |
|---|---|
| `stream::server` | Writes without blocking and tries again every 5 ms: a blocking write that runs out of time may lose count of what was sent |
| `discovery` | Ignores "connection reset", which only reports an earlier request that nobody took |
| `config` | Settings in `%APPDATA%`. The delay file counts while its program holds it open |
| `tui::background` | Asks the console through its own functions |
| `tui` | Waits for keys in steps of 5 ms: the console's own wait ends only every 15.6 ms |

## Data flow

```text
today:    Tone -> FrameWriter -> [bounded ring] -> FrameReader -> s16le -> WAV file
                                                                         -> HTTP -> Sonos
          file -> decoder -> [rate reduction] -> f32 -> volume -> sound service
                                              -> s16le -> HTTP -> Sonos
          sound service -> capture thread -> [bounded ring] -> pacing -> s16le -> HTTP -> Sonos
          keys or typed commands -> Control -> effects -> Player -> Output or Cast -> events -> Control

planned:  Spotify -> ring -> sound service
                          -> HTTP stream -> Sonos / UPnP
```

## Finding and driving a speaker

```text
SSDP search, one thread per interface -> address
  -> GetZoneGroupState on that address, one thread per device -> Household
chosen speaker -> its group coordinator
  -> listen -> SetAVTransportURI -> Play -> speaker GETs the URL
  -> poll GetMediaInfo and GetTransportInfo until it stops
```

Speakers found before are asked directly while the search runs, so they are listed at once.
Their addresses are in the file `speakers` beside the settings. One that is gone is ignored.

A typed address skips the search. Any one player knows the whole system, so its
answer gives every name, address and group in one request. Only the address is
taken from a device's URLs; the paths are Sonos's fixed ones.

The HTTP server serves one random path to the coordinator's IP address only, and
refuses the rest. It answers byte ranges, which Sonos may use after a pause. The
receiver sets the pace: when it stops reading, only its own connection thread blocks.
For live audio the clock sets the pace instead; see "Playing system sound".

## Playing on this computer

Each track is one stream to the sound service, as 32-bit samples. The service asks for
audio when its buffer (250 ms) has room, and `output`'s thread decodes just that much. There
is no ring: nothing here has to answer faster than the buffer lasts.

| Action | What happens |
|---|---|
| Pause, resume | The service holds the stream and continues it; nothing is lost |
| Seek, next, another output | The stream is dropped, which is silent at once, and a new one starts |
| Volume | Applied to the samples, gliding, and heard one buffer later. 100% changes no sample. The service's own volume is left alone |
| End of track | The service says when the last sample was heard; the next stream follows |

The position is what the service has played, minus its delay. The last 2 seconds sent are
kept, so that the spectrum can show what is heard now and not what was decoded last.
If the service goes away, playback ends with an error.

On Windows, a thread asks every 20 ms how much room the buffer has, and the position is the
stream's own clock. Windows moves the sound along when the user picks another default output.

macOS works the same way with one difference: it calls into the program for audio, on a thread
that must never wait. That thread only takes frames from the bounded ring, which the 20 ms
thread fills. The position is what was taken, minus the latency that the output reports.

## The interface

The main thread draws about 30 pictures per second and reads keys. The player runs on its
own thread, exactly as for `play`; keys become its `Input`s and its notices come back over
a channel. Two helper threads end by themselves: one reads titles and lengths, one searches
for speakers. `app` touches neither terminal nor player, so its tests are plain function
calls, and `view` is tested by drawing into memory.

The main thread never waits for a speaker. The thread of a new stream first waits for the
one before it, which may have the same speaker and has the same port.

`screen` writes each picture in one piece, marked so that terminals show it only when it is
complete, and sends only the colours that change. While nothing sounds, the lists are drawn
ten times per second; a key is still answered at once.

## The visualizer

```text
Music:         Output::heard -> Status notice --+
On a speaker:  cast::Clock -> position -> Shadow+
System audio:  Capture -> ring -> 2048 samples -+-> Ear -> Sound -> Scene -> Canvas -> terminal
```

`App::wants_device` alone decides the source: system audio if the user asked for it, or if
the visualizer is open and no music plays. The recording runs only while it is wanted.

`Ear` makes quiet and loud music look alike by scaling to the loudest sample of the last
seconds; below a floor, it is silence. A beat is bass that jumps above its own recent average.

`Show` holds the scene and changes it: when asked, after a time, or once in every gap that is
long enough. During a change both scenes go on, also in a morph. It pairs the characters of the
two first pictures by halving both sets along columns and rows in turn, and makes a smooth field
of ways from that, which bends whatever the scenes draw from then on. A change that begins during
another keeps that one going as its old picture, up to two deep.

`SPECS` in `settings` is one table of everything that can be set. The panel, the file and the
command line follow it. Reactivity is applied in `Settings::tune` before a scene sees the
sound, so no scene can forget it.

A scene gets a cleared canvas, the sound and three clocks: `dt`, `time`, and `flow`, which
runs faster in loud music. It draws light and hue; the canvas chooses the character and the
palette the colour. Shapes hide each other through a depth value per cell. If a picture takes
over 20 ms, scenes that calculate every cell get a larger `stride` and become coarser instead
of slower.

To add a scene: write a `Scene`, add it to `SCENES`. The tests then draw it at several sizes,
check that it is ASCII, moves, is never nearly empty, never jumps, and obeys every slider.
`cargo test --release --test scenes -- --ignored` does so for a whole loop. `cargo test --release --lib gallery -- --ignored
--nocapture` prints it.

The scenes in `waves` and `physics` follow real laws, each simplified where it does not show:

| Scene | Law | Simplified |
|---|---|---|
| `surf` | None. The wave is an ellipse, drawn further round where it has broken | All of it |
| `ocean` | Waves in deep water: speed from length. Ten waves, one for each part of the spectrum | Waves do not act on each other |
| `chladni` | Nodal lines of a square plate, as sums of two cosine products | The usual approximation, not the exact modes of a free plate; sand drifts to the lines instead of bouncing there |
| `black-hole` | Light in Schwarzschild's space: `u'' = 3u^2 - u`; Doppler and gravity change the brightness | The eye is infinitely far away; the stars use a formula for a thin lens; colours are not physical |
| `galaxies` | Restricted three-body problem: stars feel two cores on a Kepler orbit | Stars do not act on each other; they fade after 7 to 19 s and are born again |
| `pendulums` | Double pendulum by Runge-Kutta, with its energy held constant | Pulled together again every 16 s |
| `hydrogen` | Real orbitals, sampled by a Metropolis walk; two at once beat against each other | The beat has one speed for all pairs |

`BlackHole` follows 512 rays once, when the scene begins, so a picture only looks them up: by
symmetry, a ray depends on nothing but the distance at which it passes the hole. `Hydrogen` scales
its orbitals at the same moment. Everything else is worked out for every picture.

### The output in the middle

```text
every program -> ad-hoc-tunes (null output) -> loopback module -> output of this computer
                                            -> system_stream   -> Sonos
```

While the interface is open, `detour` makes an output of its own the default one. A second
process of this program (`hold-output`) owns it and takes wishes, one per line, through a pipe:
`to <output>` or `away`. When the pipe ends, which the system sees to however the interface dies,
or on SIGTERM, SIGHUP, SIGINT or SIGQUIT, it restores the old default and removes its modules.

It locks a file beside the service's socket and notes the old default there. SIGKILL cannot be
handled, but it frees the lock: the next start then finds an output that nobody has a claim to,
goes back to the noted one and removes it. `play` does this too.

**On Windows** there are no outputs made by programs:

```text
every program -> default output, muted unless it is the chosen one
  recording of the programs, before any volume or mute -> thread of `hold-output` -> chosen output
                                                       -> system_stream -> Sonos
```

`hold-output` mutes the default output for `away` and for another output, and notes its name in
the locked file first. A mute that the user made is not noted and stays. It looks four times a
second whether the default output is another one now. Killed, it leaves a note that nobody has
a claim to, and the next start ends that mute.

**On macOS** a recording of the programs can also mute them, on every output:

```text
every program -> its own output, unless a recording mutes it
  recording of the programs, before any volume or mute -> thread of `hold-output` -> chosen output
                                                       -> system_stream -> Sonos
```

For the default output, `hold-output` does nothing at all. For another one it holds such a
recording and plays it there, and for `away` it holds one that nobody reads. The next recording
starts before the last one ends, so nothing is heard in between. macOS ends a recording with its
process, so even SIGKILL leaves nothing behind and there is nothing to note.

Without the permission to record, macOS gives silence and no error, but would still mute. So
before the first recording, `macaudio` plays far too quietly to be heard and records only
itself. If that is silent, it reports the missing permission and mutes nothing.

What `hold-output` plays is a copy. Its process number is in a file that Windows deletes with
the process, and that counts on macOS only while the process has it locked. Every recording leaves that process out.

`Ui::reconcile` compares, for every picture, the speaker that should get the system audio
(`App::speaker`) with the one that does. The stream runs for as long as a speaker is chosen.
Our own music plays on the default output without naming it, so it takes the same way.

`Ui::route` leads the detour to the chosen output of this computer. If that disappears, the sound
goes to the output from before, or to any other.

`mixer` is a thread for both volumes, so a slow speaker cannot hold up the picture. It looks
once a second and adds up the keys that arrive in between.

### In step with a speaker

A Sonos tells its position in whole seconds only. Each answer still limits when the first
sample was heard to one second, and answers at different moments limit it further. `Clock`
keeps the limits and asks again exactly when the next second may begin, which halves them each
time, down to 50 ms either way.

From then on it checks both limits again after every 5 seconds of rest, with one question just
after the later and one just before the earlier. Both answers are known beforehand unless the
speaker has moved. An answer outside the limits moves them by 20 ms, and by twice as much for
each further one; if that is not enough, everything is measured again. The last delay stays in
use meanwhile, as it does when an answer is lost. A slow answer only says less. A pause,
buffering or a new stream starts from nothing. `stream_system` asks between its polls, on the
thread that controls the speaker and never on the one that sends audio.

The interface takes on a new delay by letting the picture run up to 10% faster or slower, and
at once if it is off by more than 500 ms (`glide`). The visualizer, the wallpaper and the
spectrum hear the same samples, so this covers all three. *Extra delay* is added after that and
takes effect at once.

For system audio, `LiveSource` notes when the newest sample was recorded and its place in the stream; `delay`
says when the speaker reaches that place. The delay goes through a small file in
`$XDG_RUNTIME_DIR` with the process number, which only counts while that process lives.

## The wallpaper

A layer is a set of points made by one formula. It starts as a dot in the middle, grows
exponentially, which looks like flying at a steady speed, and starts over with new points once
it has passed. The layers are spread evenly over this way, so there is always something to see.
Points beyond the farthest corner are skipped before any other work, and light fades towards the
edge. Light is collected per dot (8, 2 or 1 per character) and fades slowly, which makes the
trails; a blurred copy per character becomes the background colour, which makes the glow.

Several wallpapers can fly at once: a change mixes the light of the next one into that of the
last. The mix of the visualizer and that of the wallpaper share one `Clock`.

The visualizer can show its scenes as light too. They then draw on a canvas with one cell per dot
(`Canvas::set_tall`), and `Flight` turns that into light, once or as many copies for the zoom.
`Film` in `visual::neon` holds the light for both and turns it into characters. It mixes light
with the background colour that the terminal reports, or leaves the background unpainted.

## From one track to the next

`Player::prepare` opens the next track 5 seconds before the end and hands it to the running
`Output`, which goes on with it in the same stream and notes the frame where it began. When that
frame is heard, `Control` ends the old session and launches the next as always, and the launch
takes over the output instead of opening one. If the order was changed meanwhile, or the sample
rates differ, a new output starts and there is a short gap.

## Playing files on a speaker

This is `play --on <speaker>` on the command line, which needs no sound service. The interface
uses system audio instead.


Every track, or the rest of one after a seek, is a WAV resource of known length. Decoding
from a position always gives the same audio, so any byte range can be produced on its
own. The connection thread decodes one block at a time, straight into the socket. There
is no ring here, because nothing has a deadline: the speaker's own buffer covers a slow
disk, and a paused speaker simply stops reading.

| Action | On the speaker |
|---|---|
| Pause | `Pause`. If it refuses, `Stop`, and the position is kept here |
| Resume | `Play`, if it still holds the paused stream. Otherwise a new stream from the kept position |
| Seek, next, previous | `Stop`, then a new stream |
| End of track | seen as `STOPPED` after all the audio was taken; then the next stream |

Positions come from the speaker (`GetPositionInfo`, whole seconds), so a restart after a
refused pause can repeat up to a second. A pause or resume made in the Sonos app is
seen by polling and adopted. One thread owns the queue and all speaker commands, so
effects cannot overlap; a speaker that does not answer delays input by up to 3 seconds
per request.

## Playing system sound

PipeWire and PulseAudio both accept PulseAudio's protocol on a local socket and offer a
monitor of every output. The capture thread asks for the default one as 48 kHz stereo and
writes it to the ring. It never waits: what does not fit is dropped and counted. A change
of default output, or a service that restarts within 10 seconds, only means a new connection.

On Windows, the thread asks every 10 ms for what all programs have played, on any output. That
recording is the same at every volume, and goes on with silence when nothing plays. macOS offers the same kind of recording, which it
converts to 48 kHz itself. Its audio thread writes to a ring of 200 ms that is read every 10 ms.

The connection thread takes audio from the ring and holds the delay steady:

| Situation | What happens |
|---|---|
| The speaker connects | The buffer's length of silence is sent at once, then what plays from now on |
| Nothing arrives for 200 ms | Silence takes its place, at normal speed, so that the speaker keeps going |
| The speaker or network was slow | Audio beyond the buffer plus 250 ms is dropped, oldest first, and counted |
| The speaker asks again, with any range | It gets a new stream; the older connection ends |

The WAV states the longest length that the format allows, 6.2 hours at 48 kHz. When it is full,
a new stream begins after a short gap. The kernel's send buffer is kept small for live
audio, because everything in it adds to the delay after a network fault.

Pausing stops the speaker and resuming starts a new stream. If the Sonos app resumes a
paused stream, it is also replaced, because what the speaker still holds is old.

The computer's clock and the speaker's differ slightly, and nothing corrects for it. A
speaker that runs fast slowly uses up the buffer and then pauses briefly to refill; at a
typical 50 millionths that takes about 3 hours for half a second.

`system_stream` does not use `Control`: there is no queue or position to manage. They come
together when the interface needs to switch between sources.

## Invariants

| Invariant | Held by |
|---|---|
| Left and right never slip out of alignment | The ring holds `Frame`, not samples |
| Queued audio is bounded and never overwritten | `FrameWriter::write` returns how much fitted |
| An underrun is silent and always reported | `FrameReader::read_or_silence` returns the padded count |
| The ring never touches the heap after setup | `tests/realtime.rs` counts heap calls |
| Only Spotify can be sent to a Connect device | `Route` can only be built by `Route::new` |
| A session is torn down before the next is launched | Effect order; exhaustive test in `control` |
| Late events from an old session change nothing | `SessionId` check; same test |
| An accepted URI is not reported as streaming | `RendererEvidence::delivery` |
| The server listens before the speaker gets the URL | `StreamServer::start` returns only once bound |
| Transport commands go to the group coordinator | `Household::coordinator`; test with a grouped speaker |
| Audio someone else started is never stopped | `Cast`'s `Drop` compares the speaker's URI first |
| A stream that is given up is stopped on the speaker | `Cast`'s `Drop`; not on Ctrl-C |
| Full volume sends the decoded samples unchanged to this computer | `Engine::fade`; byte comparison in `tests/output.rs` |
| 16-bit audio reaches the network unchanged | `Frame::to_s16le` test over all values; byte comparison in `tests/player.rs` |
| Any position decodes to the same audio as playing up to it | `tests/media.rs` for every format; Opus within 16-bit rounding |
| Live audio is never late by more than the buffer, 250 ms and what the speaker and socket hold | `LiveSource::write`; tests with a slow receiver |
| Silence never hides a broken sound service | `Capture::failure` ends the stream after 10 s |
| Silence never hides a broken file | at most 2 s in a row for undecodable audio, always counted and reported |
| A crash inside a decoder ends only that track | `guarded` in `media` |
| A copy of the sound is never recorded again | `Passer` in `winaudio` and `macaudio`; `tests/windows.rs`, `tests/macos.rs` |
| A mute made here does not outlive the program | `detour::Claim` on Windows, the system on macOS; `tests/windows.rs`, `tests/macos.rs` |
| Nothing is muted on macOS without the permission to record | `macaudio::Loopback::listen` checks first |
| A search never needs a chosen player | `find` takes none; test in `tests/speakers.rs` |

The `control` test tries every sequence of up to five steps from 13 commands
and six event types, including events from old sessions. That is an exhaustive
check to that depth, not a proof for longer histories. It assumes the executor
runs effects in order and finishes each teardown before the next launch.

`position` is a time, not a frame count, so it means the same at every sample rate.

## Where later milestones attach

Modules are added when they have working code, never as empty placeholders.
Each new module needs a rule in `xtask/src/boundaries.rs`.

The order follows the current focus: the terminal first, without a Sonos at hand.

| Milestone | State | Modules |
|---|---|---|
| 1 Foundation, test tone, playback state | done | `domain`, `audio`, `control`, `stream` |
| 2 Sonos: files and system sound | done; checks on a real speaker are deferred | `discovery`, `sonos`, `cast`, `player`, `capture` |
| 3 Playing on this computer | done | `pulse`, `output` |
| 4 Command line and interface | done; may still grow: artwork, playlists | `tui`, `visual`, `config`, `detour`, `main`, later `artwork` |
| 5 Network output, remaining | open | generic UPnP renderers |
| Windows | done; real speakers open | `winaudio`, `capture`, `output`, `detour` |
| macOS | done; real speakers open | `macaudio`, `capture`, `output`, `detour` |
| 6 Spotify | open | `spotify`, isolated so nothing else sees its types |
