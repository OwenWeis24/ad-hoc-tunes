# Architecture

## Modules that exist

One package (library plus a thin binary) and one development tool, `xtask`.

| Module | Owns | May depend on |
|---|---|---|
| `domain` | Sources, destinations, valid routes, session numbers, sample rate | nothing |
| `audio` | Stereo frames, the bounded ring, signal generation | `domain` |
| `control` | Playback state; turns commands and events into effects | `domain` |
| `stream` | WAV framing, evidence that a receiver is taking the stream | `audio`, `domain` |
| `test_tone` | The end-to-end slice behind `test-tone` | `stream`, `audio`, `domain` |
| `main` | Arguments and exit codes | all |

`cargo xtask verify` enforces the last column, bans file, network, lock and print
use in `audio`, and rejects any module that has no rule
(`xtask/src/boundaries.rs`). The check reads text, not parsed Rust, so it stops
mistakes rather than determined evasion.

## Data flow

```text
today:    Tone -> FrameWriter -> [bounded ring] -> FrameReader -> s16le -> WAV file

planned:  Spotify / files / capture -> ring -> device callback
                                            -> HTTP stream -> Sonos / UPnP
          commands -> Control -> effects -> engines -> events -> Control
```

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

The `control` test tries every sequence of up to five steps from seven commands
and five event types, including events from old sessions. That is an exhaustive
check to that depth, not a proof for longer histories. It assumes the executor
runs effects in order and finishes each teardown before the next launch.

`position_frames` is counted at the source's sample rate, so a change of output
rate must not rescale it.

## Where later milestones attach

Modules are added when they have working code, never as empty placeholders.
Each new module needs a rule in `xtask/src/boundaries.rs`.

| Milestone | Modules to add |
|---|---|
| 2 Network output | `discovery` (SSDP, descriptions), `sonos` (SOAP, group coordinator), HTTP server in `stream`, mock renderer under `tests/` |
| 3 Local playback, capture | `media` (decode, tags), `output` (devices), `capture` (PipeWire), queue in `control`, `config` |
| 4 Spotify | `spotify`, isolated so nothing else sees its types |
| 5 Interface | `tui`, `spectrum`, `artwork` |
