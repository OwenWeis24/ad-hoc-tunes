# ad-hoc-tunes

A Linux-first music player for the terminal, written in Rust. It has a full-screen
interface (TUI) and a plain command line (CLI). It sends everything your computer plays to a
Sonos speaker, plays your music files there or on this computer, and has a full-screen ASCII visualizer and a neon wallpaper for anything your computer plays.

**Status: early.** Playing on this computer is tested against real PipeWire and PulseAudio
services, but not yet by ear on real sound hardware. Files have worked on a real Sonos;
system sound has only been tested against a simulated one. There is no Spotify yet. The
capability table in [docs/VERIFICATION.md](docs/VERIFICATION.md) is the current truth.

## Install on Ubuntu or Raspberry Pi OS

It needs a 64-bit system with PipeWire or PulseAudio, which the desktop versions have.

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

3. Download, build and install. The first build also downloads the compiler version that
   `rust-toolchain.toml` names:

   ```sh
   git clone https://github.com/OwenWeis24/ad-hoc-tunes
   cd ad-hoc-tunes
   cargo install --path . --locked
   ```

   This puts `ad-hoc-tunes` into `~/.cargo/bin`, which rustup adds to your `PATH`.

4. Open it, with or without your music:

   ```sh
   ad-hoc-tunes
   ad-hoc-tunes ~/Music        # not yet installed? use: cargo run --release -- tui ~/Music
   ```

To update later: `git pull && cargo install --path . --locked`.

## The interface

```sh
ad-hoc-tunes                                  # the main page
ad-hoc-tunes <file-or-folder>...              # opens your music at once
ad-hoc-tunes tui --on "Gallery"               # sends the computer's sound there at once
```

**The main page** shows what the computer plays, the output button and the volume. Press `o`
or `Enter` for the button, then choose with `↑` `↓` and `Enter`:

- **A Sonos speaker** takes over the sound of the whole computer, from every program. The
  computer itself goes quiet. It gets its output back when you choose it again or quit, and
  also if the terminal is closed or the program crashes. This replaces what the speaker was
  playing.
- **An output of this computer** becomes the default for every program, as in your sound
  settings. That stays so after you quit.

| Key | To |
|---|---|
| `+` `-` | volume of this computer |
| `<` `>` | volume of the Sonos speaker, or of its group |
| `←` `→` or `h` `l` | with your own music: 5 seconds back, forward |
| `Space` | pause or resume the sound on the speaker |
| `f` | open the music folder (`~/Music`, or what you opened), and go back |
| `o` or `Enter` | choose the output; this also looks for new speakers |
| `d` | show everything this computer plays, also while your own music plays |
| `v`, `w` | visualizer, wallpaper |
| `?`, `q` | help, quit |

**The music folder** plays your own files. They are part of the system audio like the sound of
any other program: one stream goes to the speaker without interruption, whatever plays, and
the music moves along when you choose another output. Keys such as pause and seek are heard on
a speaker about two seconds later, because that is how far it is behind.

Tracks follow each other without a gap if they have the same sample rate. Otherwise there is
a short one, about 0.1 s.

| Key | To |
|---|---|
| `Enter` | play the selected track |
| `Space` or `p` | pause or resume |
| `n`, `b` | next track; start of this track, or the previous one in its first 3 seconds |
| `←` `→` or `h` `l` | move by 5 seconds; `H` `L` by 30 |
| `+` `-`, `>` `<` | volume of this computer, of the speaker |
| `↑` `↓` or `k` `j`, `PgUp` `PgDn`, `g` `G` | move in the list |
| `/` | show only what contains the words you type; `Esc` clears |
| `o` | choose where to play: an output of this computer or a Sonos speaker. The music moves along |
| `v`, `w` | open the visualizer or the wallpaper, see below |
| `f` or `Esc` | back to the main page |
| `d` | system audio: show everything this computer plays, not only this program's music |
| `s`, `r` | shuffle, repeat |
| `?`, `q` | help, quit |

The bars show what is being heard, on a Sonos as well. Titles and lengths of the first 500 files
are read in the background; the others appear when they are played. Exact colours need a
terminal that sets `COLORTERM=truecolor`; others get their own 16 colours.

## The visualizer

```sh
ad-hoc-tunes visualize                        # no music files needed
ad-hoc-tunes visualize mandelbrot --palette amber
ad-hoc-tunes visualize --mix --speed 60       # changes the scene by itself, slowly
ad-hoc-tunes visualize --every 20 --gap 1 --transition melt --render lightweight
ad-hoc-tunes visualize --list
```

Or press `v` in the interface. It has two **sources**, and picks the right one by itself:

- **Music**: what this program plays, on this computer or on a speaker.
- **System audio**: everything that leaves the computer's default output, from a browser, a
  game or any other program. It is used whenever no music plays here; `d` chooses it always.

It only listens and never changes the sound, and it does not use the microphone.

A **scene** is one of 17 moving pictures, made of plain ASCII characters or of glowing dots:

| Scenes | |
|---|---|
| Solid shapes | `donut` (a torus), `knot`, `klein` (a Klein bottle), `sponge` (a Menger sponge) |
| Four dimensions | `tesseract`, `24-cell`, `600-cell`, `hopf` (the Hopf fibration) |
| Fractals and chaos | `mandelbrot` (an endless zoom), `julia`, `attractor` (Lorenz, Aizawa, Thomas, Halvorsen) |
| Sound itself | `ridges` (the spectrum as mountains), `scope` (the wave drawn against itself in 3D) |
| Retro | `tunnel`, `fire`, `life` (Conway's Game of Life), `sunflower` |

| Key | To |
|---|---|
| `←` `→` | previous, next scene. The mix stays on and goes on from there |
| `↑` `↓` | all scenes faster, slower: 10 to 400% |
| `t` | style: `ascii`, `dots` or `blocks` |
| `z` | zoom: fly into the scene, out of it, or off |
| `c` | next palette: synthwave, phosphor, amber, ember, ice, rainbow, paper |
| `s` | all settings, in a panel beside the picture |
| `m` | mix: let the scenes change by themselves |
| `w` | to the wallpaper |
| `e` | choose which scenes are in the mix; `Space` adds or removes, `a` all or none |
| `x` | add the current scene to the mix, or remove it |
| `[` `]` | less, more reactivity of this scene |
| `{` `}` | less, more reactivity of all scenes together |
| `r` | render mode |
| `d` | switch between system audio and music |
| `i` | keep or hide the line at the bottom, which otherwise goes away after 5 seconds |
| `Space`, `n`, `b`, `+`, `-` | control the music, as in the list |
| `v` or `Esc`, `?`, `q` | back to the list, help, quit |

**The mix** moves from scene to scene at three signals, and you can use any of them:

- you press `←` or `→`, at any time. The time then begins again;
- a time has passed: 5 seconds to 10 minutes, or off;
- the sound has a gap, as between two songs: from 0.1 to 5 seconds long, or off. You also
  set how quiet a gap is.

It shuffles, or keeps the order, through the scenes you chose. The transition is a morph (one
shape bends into the next while both keep moving), dissolve, melt, iris, wipe, glitch, cut or a
surprise, and takes 0.2 to 6 seconds. You can go on to the next scene in the middle of one.

**Style and zoom.** `dots` and `blocks` draw the scene as light on fine dots, with a neon glow
and trails. **Zoom** flies through endless copies of it, as in the wallpaper, in any style. From
the command line: `ad-hoc-tunes visualize knot --style dots --zoom in`. *Background* is about
what is behind the light:

| | |
|---|---|
| `blend` | your terminal's colour with the glow mixed into it, if the terminal tells its colour |
| `terminal` | your terminal's own. Nothing is painted, which is also right for transparent windows |
| `black` | painted black |

**Speed** is how fast the scenes move, whatever plays: one slider for all scenes, on `↑` `↓`,
and one for each scene. They multiply. The times of the mix stay as you set them.

**Reactivity** goes from 0 to 200%, in the settings (`s`). *All scenes* turns everything up or
down. Below it are sliders for the notes, bass, beat and speed-up (how much louder music
moves faster) of all scenes. Every scene also has
the same five for itself. They multiply: all at 50% and one scene at 200% leaves that scene as it
was.

**Render modes** are presets for the load, the same in the visualizer and the wallpaper: `r`, or
`--render lightweight`. They change the frame rate, detail and colours, which you can also set
one by one:

| Mode | Pictures per second | Detail and colours |
|---|---|---|
| `balanced` | 30 | full |
| `quality` | 60 | full |
| `performance` | 60 | reduced |
| `lightweight` | 15 | reduced, for a slow computer or SSH |

**Light terminals** work with every palette. The program asks the terminal for its background;
if yours does not answer, set *Background* to light.

**With a Sonos** the picture waits for the sound. The program measures when the speaker really
plays, within a few seconds of the start of a track, and shows the delay in the bottom line.
This works for music and for system audio, also while `stream-system` runs in another terminal. A speaker can
only say what it believes; if picture and sound still differ, set *Extra delay*, which goes
both ways.

Settings are kept in `~/.config/ad-hoc-tunes/visualizer.conf`. Options on the command line
count for one time only, unless you then change a setting, which saves all of them.

Some scenes pulse with the beat, which can bother people who are sensitive to flicker.

## The wallpaper

An endless flight into the middle of the screen, through layers of glowing particles whose
paths are mathematical formulas (Hopalong, Clifford, De Jong, Gumowski-Mira and others). It
moves with whatever the computer plays. Press `w`, or start with it:

```sh
ad-hoc-tunes wallpaper
ad-hoc-tunes wallpaper mandala
ad-hoc-tunes wallpaper warp --zoom 150 --hue 200 --style blocks
ad-hoc-tunes wallpaper --mix                  # one look turns into the next
ad-hoc-tunes wallpaper --order random --every 20   # endless new ones
ad-hoc-tunes wallpaper --list                 # every look and setting
```

It comes in six looks: `neon`, `mandala`, `nebula`, `warp`, `lattice` and `calm`.

| Key | |
|---|---|
| `←` `→` | previous, next look. The mix stays on and goes on from there |
| `↑` `↓` | zoom faster, slower |
| `s` | all settings: pattern, movement, colour, sound, drawing |
| `g` | new pattern now |
| `x` | surprise: new patterns, colours and movement |
| `m` | mix: let the wallpapers change by themselves |
| `o` | order of the mix: shuffle, in order, random |
| `a` | add this look to the mix, or remove it |
| `r` | render mode: balanced, quality, performance, lightweight |
| `y`, `c`, `t` | symmetry, colours, style (dots, blocks, ascii) |
| `[` `]` | the shape reacts less, more to sound: its size, turning and lights |
| `{` `}` | the screen reacts less, more to sound: zoom, flash and glow |
| `i` | keep or hide the line at the bottom |
| `v` | to the visualizer |
| `w`, `Esc` | back |

**The mix** works as that of the visualizer: it goes on after a time, on a gap in the sound, or
when you press `→`, and you choose which looks take part. In the order *random* every next
wallpaper is generated anew, and `←` brings the last ones back. A change is a fade, iris, wipe,
dissolve or a surprise; both wallpapers keep flying meanwhile. A look that you made yourself is
kept as `custom` and can take part too.

**Background** is `black`, `terminal` or `blend`, as described for the visualizer.

- Everything stays inside the window. Particles go out before they reach its edge; *Edge
  fade* says how early.
- It needs a font with Braille dots; if yours has none, use `--style blocks` or `ascii`.
- It pulses with the beat. If flashing light bothers you, set *Beat* to 0 or use `calm`.
- For less load, choose the render mode `lightweight` or `performance` with `r`. A *Neon glow*
  of 0 also leaves much less to send to the terminal, which helps over SSH.
- Changes made with keys are kept in `~/.config/ad-hoc-tunes/wallpaper.conf`. Its settings are
  separate from those of the visualizer.

## The command line

```sh
ad-hoc-tunes play [options] <file-or-folder>...
ad-hoc-tunes outputs                          # this computer's outputs; * is the default
```

| Option, also for `tui` | Meaning |
|---|---|
| `--on <where>` | an output from `outputs`, or the name or IP address of a speaker |
| `--shuffle`, `--repeat` | random order; start over after the last track |
| `--volume <0-100>` | on this computer only, default 100 |
| `--port <port>` | where a speaker fetches the audio, default 5901 |
| `--` | everything after this is a file, even if it starts with `-` |

It plays MP3, FLAC, WAV, Ogg Vorbis, Opus and M4A or AAC (AAC-LC and ALAC), mono or
stereo. HE-AAC, protected (DRM) files and more than two channels do not work. A folder
stands for all the music inside it, in order of path and number. Rates above 48 kHz are
lowered to 48 or 44.1 kHz. A Sonos gets 16-bit audio, so 24-bit files lose their extra
depth there.

While it plays, type a command and press Enter:

| Type | To |
|---|---|
| `p` | pause or resume |
| `n` | play the next track |
| `b` | go to the start of the track, or to the previous one in its first 3 seconds |
| `+30`, `-10` | move by that many seconds |
| `1:30` | go to that time |
| `v 50` | set the volume, on this computer only |
| nothing | see the position |
| `q` | stop and quit |

On this computer, tracks of the same sample rate follow without a gap; on a speaker, `play` pauses between them. A file that cannot be played is named and skipped.
Damaged parts of a file become silence and are reported.

## Play on a Sonos speaker

The computer must be on the same network as the speakers. You do not need to know an IP
address.

```sh
ad-hoc-tunes speakers                         # lists each one's IP address and room name
ad-hoc-tunes play --on "Gallery" ~/Music      # check the speaker's volume first
ad-hoc-tunes stream-tone "Gallery"            # if that fails: a tone, without any music file
```

`play "Gallery" ~/Music`, the earlier form, still works. Pausing in the Sonos app works too.

## Play everything the computer plays

```sh
ad-hoc-tunes stream-system <name-or-ip> [--port <port>] [--buffer <ms>]
```

This sends the sound of the default output, from every program, to the speaker until you
quit. Unlike the interface, it leaves the computer's own output on. It needs PipeWire or PulseAudio, which the desktop versions of Ubuntu and Raspberry Pi OS have. Run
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
ad-hoc-tunes stream-tone <name-or-ip> [secs] [--port <port>]   # 3 to 600 s, default 10
ad-hoc-tunes test-tone /tmp/tone.wav 2   # write the tone to a file instead; default 1 s
ad-hoc-tunes --help                      # or --version
```

On a speaker, `play`, `stream-system` and `stream-tone` replace what it is playing and do
not restore it. They leave its volume alone; only `>` and `<` in the interface change it. A grouped speaker plays on its whole group. Ctrl-C ends the
program without telling the speaker to stop; it runs out of audio on its own.

`test-tone` refuses to overwrite an existing file. Exit codes: 0 success, 1 failure,
2 wrong arguments.

## When it does not work

"No PipeWire or PulseAudio service found": run it as the user who is logged in to the
desktop, without `sudo`. Over SSH, that user must also be logged in on the computer itself.

The rest of this section is about Sonos speakers.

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
