use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Error;
use super::source::Source;
use crate::audio::{Decimator, Frame};
use crate::domain::SampleRate;

/// Rates that network speakers accept. Whole multiples of one are lowered to it.
const RATES: [u32; 8] = [
    48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 11_025, 8_000,
];
const FACTORS: [u32; 4] = [1, 2, 4, 8];

/// A file that has been opened once and found playable.
#[derive(Clone, Debug)]
pub struct Track {
    path: PathBuf,
    label: String,
    rate: SampleRate,
    factor: usize,
    frames: u64,
}

impl Track {
    pub fn open(path: &Path) -> Result<Self, Error> {
        guarded(|| Self::inspect(path))
    }

    fn inspect(path: &Path) -> Result<Self, Error> {
        let mut source = Source::open(path)?;
        let native = source.rate();
        let (factor, rate) = FACTORS
            .into_iter()
            .filter(|factor| native.is_multiple_of(*factor))
            .map(|factor| (factor, native / factor))
            .find(|(_, rate)| RATES.contains(rate))
            .and_then(|(factor, rate)| Some((factor, SampleRate::new(rate)?)))
            .ok_or_else(|| Error::new(format!("unsupported sample rate {native} Hz")))?;
        let label = match source.tags() {
            (Some(artist), Some(title)) => format!("{artist} - {title}"),
            (None, Some(title)) => title,
            _ => file_name(path),
        };
        let frames = match source.declared_frames() {
            Some(frames) => frames,
            None => source.count_rest(),
        };
        Ok(Self {
            path: path.to_owned(),
            label,
            rate,
            factor: factor as usize,
            frames: frames.div_ceil(u64::from(factor)),
        })
    }

    /// Artist and title, or the file name. Free of control characters.
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn rate(&self) -> SampleRate {
        self.rate
    }

    /// Length at `rate()`. The audio itself can turn out shorter or longer when
    /// the file is cut off or states its length wrongly.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.frames as f64 / f64::from(self.rate.hz()))
    }

    /// Decodes from the given frame on. Equal positions give equal audio.
    pub fn read_from(&self, frame: u64) -> Result<Reader, Error> {
        guarded(|| self.reader(frame))
    }

    fn reader(&self, frame: u64) -> Result<Reader, Error> {
        let mut source = Source::open(&self.path)?;
        let mut out = Vec::new();
        let mut target = frame * self.factor as u64;
        let mut decimator = None;
        if self.factor > 1 {
            let mut filter = Decimator::new(self.factor);
            let before = target.min(filter.reach() as u64);
            let missing = filter.reach() - before as usize;
            filter.push(&vec![Frame::SILENCE; missing], &mut out);
            target -= before;
            decimator = Some(filter);
        }
        let ended = !source.skip_to(target)?;
        Ok(Reader {
            source,
            decimator,
            out,
            fresh: true,
            ended,
        })
    }
}

/// Turns a crash inside a decoder, which a damaged file can cause, into an error.
fn guarded<T>(work: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(Error::new("the decoder failed on this file")))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub struct Reader {
    source: Source,
    decimator: Option<Decimator>,
    out: Vec<Frame>,
    /// The source's current block has not been handed out yet.
    fresh: bool,
    ended: bool,
}

impl Reader {
    /// The next block, never empty, or `None` at the end of the file.
    pub fn next_block(&mut self) -> Result<Option<&[Frame]>, Error> {
        if self.ended {
            return Ok(None);
        }
        let result = guarded(|| self.fill());
        self.ended = !matches!(result, Ok(true));
        result?;
        let block = match self.decimator {
            None => self.source.block(),
            Some(_) => &self.out,
        };
        Ok(Some(block).filter(|block| !block.is_empty()))
    }

    /// Prepares the next block. Returns false if it is the last one.
    fn fill(&mut self) -> Result<bool, Error> {
        self.out.clear();
        loop {
            let more = std::mem::take(&mut self.fresh) || self.source.advance()?;
            let Some(filter) = &mut self.decimator else {
                return Ok(more);
            };
            if more {
                filter.push(self.source.block(), &mut self.out);
            } else {
                let tail = vec![Frame::SILENCE; filter.reach()];
                filter.push(&tail, &mut self.out);
            }
            if !more || !self.out.is_empty() {
                return Ok(more);
            }
        }
    }

    /// Undecodable pieces that were replaced by silence so far.
    pub fn damaged(&self) -> u64 {
        self.source.damaged
    }
}
