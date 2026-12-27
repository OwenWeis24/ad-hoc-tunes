use std::fs::File;
use std::path::Path;
use std::sync::LazyLock;

use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as Fault;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::well_known::{FORMAT_ID_ADTS, FORMAT_ID_MP3};
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::StandardTag;
use symphonia::core::units::{TimeBase, Timestamp};

use super::Error;
use crate::audio::Frame;

/// Decoded and dropped before a seek target, so that codecs which build on
/// earlier packets (MP3, Opus, Vorbis) have settled when it is reached.
const SETTLE_MS: u64 = 250;
/// Longest run of undecodable audio that is replaced by silence.
const MAX_SILENCE_SECONDS: u64 = 2;

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut codecs = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut codecs);
    codecs.register_audio_decoder::<symphonia_opus::OpusDecoder>();
    codecs
});

/// The decoded audio of one file at its own sample rate, block by block.
pub(super) struct Source {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    time_base: TimeBase,
    rate: u32,
    /// Encoder delay that the file's positions include but listeners should not
    /// hear. Only Opus has it: for other formats, position 0 is the real start.
    delay: u64,
    /// The current block, and the file position of its first frame.
    block: Vec<Frame>,
    start: u64,
    samples: Vec<f32>,
    silenced: u64,
    pub damaged: u64,
}

impl Source {
    /// Opens a file with its first block decoded, which proves that it is
    /// playable and shows its real sample rate.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let file = File::open(path).map_err(Error::new)?;
        if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
            return Err(Error::new("not a regular file"));
        }
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(extension);
        }
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let format = symphonia::default::get_probe()
            .probe(&hint, stream, Default::default(), Default::default())
            .map_err(|error| {
                Error::new(format!("not a supported audio file, or damaged ({error})"))
            })?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| Error::new("the file has no audio"))?;
        let codec = track
            .codec_params
            .as_ref()
            .and_then(|codec| codec.audio())
            .ok_or_else(|| Error::new("unknown audio codec"))?;
        let decoder = CODECS
            .make_audio_decoder(codec, &AudioDecoderOptions::default())
            .map_err(Error::new)?;
        let delay = match codec.codec {
            CODEC_ID_OPUS => track.delay.unwrap_or(0).into(),
            _ => 0,
        };
        let (track, time_base) = (track.id, track.time_base);
        let mut source = Self {
            format,
            decoder,
            track,
            time_base: time_base.ok_or_else(|| Error::new("the file has no time scale"))?,
            rate: 0,
            delay,
            block: Vec::new(),
            start: 0,
            samples: Vec::new(),
            silenced: 0,
            damaged: 0,
        };
        if !source.advance()? {
            return Err(Error::new("the file contains no audio"));
        }
        source.start = 0;
        Ok(source)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn block(&self) -> &[Frame] {
        &self.block
    }

    /// The artist and title tags.
    pub fn tags(&mut self) -> (Option<String>, Option<String>) {
        let (mut artist, mut title) = (None, None);
        let mut metadata = self.format.metadata();
        loop {
            let tags = metadata.current().into_iter().flat_map(|revision| {
                let tracks = revision.per_track.iter().map(|track| &track.metadata);
                std::iter::once(&revision.media)
                    .chain(tracks)
                    .flat_map(|container| &container.tags)
            });
            for tag in tags {
                match &tag.std {
                    Some(StandardTag::Artist(text)) => keep_longer(&mut artist, text),
                    Some(StandardTag::TrackTitle(text)) => keep_longer(&mut title, text),
                    _ => {}
                }
            }
            if metadata.pop().is_none() {
                return (artist, title);
            }
        }
    }

    /// The length in frames as the file declares it. `None` if it does not, or
    /// if the format only allows an estimate.
    pub fn declared_frames(&self) -> Option<u64> {
        let track = self.format.tracks().iter().find(|t| t.id == self.track)?;
        match self.format.format_info().format {
            FORMAT_ID_ADTS => return None,
            // Encoder delay is only known from a LAME header, which has the length too.
            FORMAT_ID_MP3 if track.delay.is_none() => return None,
            _ => {}
        }
        let frames = self.frames(track.duration?.get());
        let frames = frames.saturating_sub(self.delay);
        (frames > 0).then_some(frames)
    }

    /// Counts the frames in the rest of the file without decoding it.
    pub fn count_rest(mut self) -> u64 {
        let mut frames = self.block.len() as u64;
        while let Ok(Some(packet)) = self.format.next_packet() {
            if packet.track_id == self.track {
                frames += self.frames(packet.dur.get());
            }
        }
        frames
    }

    /// Moves so that the current block begins exactly at `target`. Returns
    /// false if the file ends before that. Only for a source just opened.
    pub fn skip_to(&mut self, target: u64) -> Result<bool, Error> {
        let target = target + self.delay;
        let settled = target.saturating_sub(u64::from(self.rate) * SETTLE_MS / 1000);
        let mut start = self.start;
        let jump = settled > self.block.len() as u64;
        if jump {
            let ticks = u128::from(settled) * u128::from(self.time_base.denom.get())
                / (u128::from(self.rate) * u128::from(self.time_base.numer.get()));
            let to = SeekTo::Timestamp {
                ts: Timestamp::new(i64::try_from(ticks).map_err(Error::new)?),
                track_id: self.track,
            };
            self.format
                .seek(SeekMode::Accurate, to)
                .map_err(Error::new)?;
            self.decoder.reset();
            if !self.advance()? {
                return Ok(false);
            }
            start = self.start;
        }
        while start + self.block.len() as u64 <= target {
            let next = start + self.block.len() as u64;
            if !self.advance()? {
                return Ok(false);
            }
            // The first packets after a jump can decode to fewer frames than
            // they last, so positions come from the file until the target.
            start = if jump { self.start } else { next };
        }
        let Some(extra) = target.checked_sub(start) else {
            return Err(Error::new("the file cannot be searched accurately"));
        };
        self.block.drain(..extra as usize);
        self.damaged = 0;
        Ok(true)
    }

    /// Decodes the next block that is not empty. Returns false at the end.
    pub fn advance(&mut self) -> Result<bool, Error> {
        self.block.clear();
        while self.block.is_empty() {
            let Some(packet) = self.format.next_packet().map_err(Error::new)? else {
                return Ok(false);
            };
            if packet.track_id != self.track {
                continue;
            }
            let start = packet.pts.get().max(0).unsigned_abs();
            match self.decoder.decode(&packet) {
                Ok(audio) => {
                    let (rate, channels) = (audio.spec().rate(), audio.spec().channels().count());
                    if !matches!(channels, 1 | 2) {
                        return Err(Error::new(format!(
                            "{channels} channels; only mono and stereo are supported"
                        )));
                    }
                    if rate == 0 || (self.rate != 0 && self.rate != rate) {
                        return Err(Error::new("the sample rate changes inside the file"));
                    }
                    self.rate = rate;
                    audio.copy_to_vec_interleaved(&mut self.samples);
                    // The Opus decoder leaves the cutting of padding to us; the
                    // others return only the frames that are meant to be heard.
                    let keep = self.frames(packet.dur.get()) as usize;
                    let padded = packet.trim_end.get() > 0 && self.delay > 0;
                    self.block.extend(
                        self.samples
                            .chunks_exact(channels)
                            .take(if padded { keep } else { usize::MAX })
                            .map(|s| Frame {
                                left: s[0],
                                right: s[channels - 1],
                            }),
                    );
                    if !self.block.is_empty() {
                        self.silenced = 0;
                    }
                }
                Err(Fault::DecodeError(_) | Fault::IoError(_)) => {
                    self.damaged += 1;
                    let frames = self.frames(packet.dur.get());
                    self.silenced += frames;
                    if self.rate == 0 || self.silenced > u64::from(self.rate) * MAX_SILENCE_SECONDS
                    {
                        return Err(Error::new("the audio is too damaged to decode"));
                    }
                    self.block.resize(frames as usize, Frame::SILENCE);
                }
                Err(error) => return Err(Error::new(error)),
            }
            self.start = self.frames(start);
        }
        Ok(true)
    }

    fn frames(&self, ticks: u64) -> u64 {
        let frames =
            u128::from(ticks) * u128::from(self.time_base.numer.get()) * u128::from(self.rate)
                / u128::from(self.time_base.denom.get());
        u64::try_from(frames).unwrap_or(u64::MAX)
    }
}

/// Files can carry the same tag twice, once cut to 30 characters (ID3v1).
fn keep_longer(kept: &mut Option<String>, text: &str) {
    let clean: String = text
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.len() > kept.as_ref().map_or(0, String::len) {
        *kept = Some(clean);
    }
}
