use std::num::NonZeroUsize;

use rtrb::{Consumer, Producer, RingBuffer};

use super::Frame;

/// Bounded wait-free queue between one producer thread and one consumer thread.
/// All allocation happens here; reads and writes never allocate, lock or block.
pub fn frame_ring(capacity: NonZeroUsize) -> (FrameWriter, FrameReader) {
    let (producer, consumer) = RingBuffer::new(capacity.get());
    (FrameWriter(producer), FrameReader(consumer))
}

pub struct FrameWriter(Producer<Frame>);

impl FrameWriter {
    /// Queues as many leading frames as fit and returns that count. The caller
    /// keeps the rest: overflow never overwrites queued audio.
    #[must_use = "frames beyond the returned count were not queued"]
    pub fn write(&mut self, frames: &[Frame]) -> usize {
        let (written, _) = self.0.push_partial_slice(frames);
        written.len()
    }
}

pub struct FrameReader(Consumer<Frame>);

impl FrameReader {
    /// Fills a prefix of `out` and returns its length.
    #[must_use = "only the returned prefix holds queued audio"]
    pub fn read(&mut self, out: &mut [Frame]) -> usize {
        let (read, _) = self.0.pop_partial_slice(out);
        read.len()
    }

    /// How many frames are queued now.
    pub fn queued(&self) -> usize {
        self.0.slots()
    }

    /// Drops up to `count` of the oldest frames and returns how many there were.
    pub fn skip(&mut self, count: usize) -> usize {
        let count = count.min(self.queued());
        self.0.read_chunk(count).map_or(0, |chunk| {
            chunk.commit_all();
            count
        })
    }

    /// Fills all of `out`, padding an underrun with silence. Returns the number
    /// of padded frames so that an underrun is always visible to the caller.
    #[must_use = "a non-zero result is an underrun"]
    pub fn read_or_silence(&mut self, out: &mut [Frame]) -> usize {
        let read = self.read(out);
        out[read..].fill(Frame::SILENCE);
        out.len() - read
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(n: u32) -> Frame {
        Frame {
            left: n as f32,
            right: -(n as f32),
        }
    }

    fn ring(capacity: usize) -> (FrameWriter, FrameReader) {
        frame_ring(NonZeroUsize::new(capacity).unwrap())
    }

    #[test]
    fn overflow_keeps_queued_audio_and_order_across_wraparound() {
        let (mut writer, mut reader) = ring(5);
        let mut next_in = 0;
        let mut next_out = 0;
        for _ in 0..50 {
            let block: Vec<_> = (next_in..next_in + 4).map(frame).collect();
            next_in += writer.write(&block) as u32;
            let mut out = [Frame::SILENCE; 3];
            let read = reader.read(&mut out);
            for got in &out[..read] {
                assert_eq!(*got, frame(next_out));
                next_out += 1;
            }
            assert!(next_in - next_out <= 5);
        }
        assert!(next_out > 5 * 10);
    }

    #[test]
    fn underrun_is_silent_and_reported() {
        let (mut writer, mut reader) = ring(8);
        assert_eq!(writer.write(&[frame(1), frame(2)]), 2);
        let mut out = [frame(9); 5];
        assert_eq!(reader.read_or_silence(&mut out), 3);
        assert_eq!(out[..2], [frame(1), frame(2)]);
        assert_eq!(out[2..], [Frame::SILENCE; 3]);
    }

    #[test]
    fn skipping_drops_the_oldest_frames_only() {
        let (mut writer, mut reader) = ring(4);
        assert_eq!(writer.write(&[1, 2, 3, 4].map(frame)), 4);
        assert_eq!((reader.skip(3), reader.queued()), (3, 1));
        let mut out = [Frame::SILENCE; 2];
        assert_eq!(reader.read(&mut out), 1);
        assert_eq!(out[0], frame(4));
        assert_eq!(reader.skip(9), 0);
    }

    #[test]
    fn preserves_order_between_threads() {
        const TOTAL: u32 = 200_000;
        let (mut writer, mut reader) = ring(64);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut n = 0;
                while n < TOTAL {
                    let block: [Frame; 16] = std::array::from_fn(|i| frame(n + i as u32));
                    let written = writer.write(&block[..16.min((TOTAL - n) as usize)]);
                    n += written as u32;
                    if written == 0 {
                        std::thread::yield_now();
                    }
                }
            });
            let mut n = 0;
            let mut out = [Frame::SILENCE; 23];
            while n < TOTAL {
                let read = reader.read(&mut out);
                for got in &out[..read] {
                    assert_eq!(*got, frame(n));
                    n += 1;
                }
                if read == 0 {
                    std::thread::yield_now();
                }
            }
        });
    }
}
