# Architecture

## Modules that exist

One package (library plus a thin binary) and one development tool, `xtask`.

| Module | Owns | May depend on |
|---|---|---|
| `domain` | Sources, destinations, valid routes, session numbers, sample rate | nothing |
| `audio` | Stereo frames, the bounded ring, rate reduction, signal generation | `domain` |
| `control` | Playback state and queue order; turns commands and events into effects | `domain` |
| `stream` | WAV framing, the HTTP server, evidence that a receiver is taking the stream | `audio`, `domain` |
| `discovery` | SSDP search; yields addresses only | nothing |
| `sonos` | Players, groups, SOAP transport control | `discovery`, `stream`, `domain` |
| `media` | Finding files, tags, decoding from any position | `audio`, `domain` |
| `cast` | One finite stream on one Sonos group: start, pause, resume, evidence, clean stop | `sonos`, `stream` |
| `player` | Runs `control` for local files: executes its effects, polls, reports | `cast`, `control`, `media`, `stream`, `audio`, `domain` |
| `tone_stream` | The network slice behind `stream-tone` | `cast`, `stream`, `test_tone`, `audio`, `domain` |
| `test_tone` | The end-to-end slice behind `test-tone` | `stream`, `audio`, `domain` |
| `main` | Arguments and exit codes | all |

`cargo xtask verify` enforces the last column, bans file, network, lock and print
use in `audio`, and rejects any module that has no rule
(`xtask/src/boundaries.rs`). The check reads text, not parsed Rust, so it stops
mistakes rather than determined evasion.

## Data flow

```text
today:    Tone -> FrameWriter -> [bounded ring] -> FrameReader -> s16le -> WAV file
                                                                         -> HTTP -> Sonos
          file -> decoder -> [rate reduction] -> s16le -> HTTP -> Sonos
          typed commands -> Control -> effects -> Player -> Cast -> events -> Control

planned:  Spotify / files / capture -> ring -> device callback
                                            -> HTTP stream -> Sonos / UPnP
          commands -> Control -> effects -> engines -> events -> Control
```

## Finding and driving a speaker

```text
SSDP search, one thread per interface -> address
  -> GetZoneGroupState on that address, one thread per device -> Household
chosen speaker -> its group coordinator
  -> listen -> SetAVTransportURI -> Play -> speaker GETs the URL
  -> poll GetMediaInfo and GetTransportInfo until it stops
```

A typed address skips the search. Any one player knows the whole system, so its
answer gives every name, address and group in one request. Only the address is
taken from a device's URLs; the paths are Sonos's fixed ones.

The HTTP server serves one random path to the coordinator's IP address only, and
refuses the rest. It answers byte ranges, which Sonos may use after a pause. The
receiver sets the pace: when it stops reading, only its own connection thread blocks.
That suits finite audio. A live source will need the bounded ring in front and a rule
for a receiver that falls behind.

## Playing files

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
| 16-bit audio reaches the network unchanged | `Frame::to_s16le` test over all values; byte comparison in `tests/player.rs` |
| Any position decodes to the same audio as playing up to it | `tests/media.rs` for every format; Opus within 16-bit rounding |
| Silence never hides a broken file | at most 2 s in a row for undecodable audio, always counted and reported |
| A crash inside a decoder ends only that track | `guarded` in `media` |
| A search never needs a chosen player | `find` takes none; test in `tests/speakers.rs` |

The `control` test tries every sequence of up to five steps from ten commands
and six event types, including events from old sessions. That is an exhaustive
check to that depth, not a proof for longer histories. It assumes the executor
runs effects in order and finishes each teardown before the next launch.

`position` is a time, not a frame count, so it means the same at every sample rate.

## Where later milestones attach

Modules are added when they have working code, never as empty placeholders.
Each new module needs a rule in `xtask/src/boundaries.rs`.

| Milestone | Modules to add |
|---|---|
| 2 Network output, remaining | generic UPnP renderers (device descriptions), live streams, reconnection, gapless playback, volume and mute readback |
| 3 Local playback, capture | `output` (devices), `capture` (PipeWire), `config` |
| 4 Spotify | `spotify`, isolated so nothing else sees its types |
| 5 Interface | `tui`, `spectrum`, `artwork` |
