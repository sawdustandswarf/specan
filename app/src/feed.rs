//! Every sample, analysed: the frames of a source pulled in order into a
//! history, and analysed block by block from a cursor, each block a hop on
//! from the last, so no sample goes unanalysed. And the books kept: frames
//! waiting to be analysed (the backlog), frames the source lost before they
//! were read, the time analysis takes per second of sound (the load), and
//! the rate frames actually come at.

use std::time::{Duration, Instant};

use audio::Gap;
use specan_dsp::Analyser;
use specan_dsp::pitch::{Pitch, Tracker};

use crate::source::Source;
use crate::view::Channel;

/// Blocks start at most this far apart, in seconds: the spectrum changes
/// twenty times a second however large the FFT.
const MAX_HOP: f32 = 0.05;
/// The input rate is measured over this long.
const RATE_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Feed {
    channels: usize,
    rate: f32,
    /// Interleaved frames from frame `start` on.
    history: Vec<f32>,
    start: u64,
    /// Where the next block to analyse starts; `None` until there is sound.
    cursor: Option<u64>,
    /// Where the next window to find the pitch of starts: its own cursor,
    /// its windows and hop not the FFT's.
    pitch_cursor: Option<u64>,
    /// Frames the source lost before they were read.
    pub lost: u64,
    /// Frames come and not yet analysed (past the newest block).
    pub backlog: u64,
    /// Seconds of analysis per second of sound, smoothed: the spectrum's,
    /// and the pitch's.
    pub load: f32,
    pub pitch_load: f32,
    /// Frames a second, as they came over the last [`RATE_EVERY`].
    pub input_rate: Option<f32>,
    meter: Option<(Instant, u64)>,
    scratch: Vec<f32>,
    block: Vec<f32>,
}

impl Feed {
    pub fn new(channels: usize, rate: f32) -> Feed {
        Feed {
            channels: channels.max(1),
            rate,
            history: Vec::new(),
            start: 0,
            cursor: None,
            pitch_cursor: None,
            lost: 0,
            backlog: 0,
            load: 0.0,
            pitch_load: 0.0,
            input_rate: None,
            meter: None,
            scratch: Vec::new(),
            block: Vec::new(),
        }
    }

    /// Frames from one block to the next for an FFT of `n`: half of it (a
    /// Hann window's overlap), or less to keep the spectrum moving.
    pub fn hop(&self, n: usize) -> usize {
        (n / 2).min((self.rate * MAX_HOP) as usize).max(1)
    }

    fn end(&self) -> u64 {
        self.start + (self.history.len() / self.channels) as u64
    }

    /// Start again from the newest frames, nothing counted lost (after a
    /// freeze, which chose to skip them).
    pub fn restart(&mut self) {
        self.history.clear();
        self.cursor = None;
        self.pitch_cursor = None;
        self.meter = None;
    }

    /// Take every frame the source has that hasn't been taken, `t` on its
    /// clock; `keep` frames back at least on the first take. Frames the
    /// source lost on the way are counted, and taking starts again after
    /// them.
    pub fn pull(&mut self, source: &Source, t: f64, keep: usize) {
        let total = source.total(t);
        let now = Instant::now();
        match self.meter {
            None => self.meter = Some((now, total)),
            Some((then, from)) if now.duration_since(then) >= RATE_EVERY => {
                let secs = now.duration_since(then).as_secs_f32();
                self.input_rate = Some(total.saturating_sub(from) as f32 / secs);
                self.meter = Some((now, total));
            }
            _ => {}
        }
        if self.history.is_empty() && self.cursor.is_none() {
            self.start = total.saturating_sub(keep as u64).max(source.oldest(total));
        }
        let oldest = source.oldest(total);
        if self.end() < oldest {
            self.lose(oldest);
        }
        let end = self.end();
        if total <= end {
            return;
        }
        match source.read(end, (total - end) as usize, &mut self.scratch) {
            Ok(()) => self.history.extend(&self.scratch),
            Err(Gap::Gone { oldest }) => {
                // Overwritten between asking and reading: from what is left.
                self.lose(oldest);
                if source.read(oldest, total.saturating_sub(oldest) as usize, &mut self.scratch).is_ok() {
                    self.history.extend(&self.scratch);
                }
            }
            Err(Gap::NotYet { .. }) => {}
        }
    }

    /// Frames before `oldest` are gone: count those not yet taken, and go on
    /// from there.
    fn lose(&mut self, oldest: u64) {
        let end = self.end();
        if oldest > end {
            self.lost += oldest - end;
            self.history.clear();
            self.start = oldest;
            // The block in hand can't be finished; the next starts afresh.
            for c in [&mut self.cursor, &mut self.pitch_cursor] {
                if c.is_some_and(|c| c < oldest) {
                    *c = Some(oldest);
                }
            }
        }
    }

    /// Analyse every whole block there is, each a hop on from the last, for
    /// at most `budget` (the rest waits for the next frame: the backlog).
    /// `channel`: which samples. `each` sees the analyser after each block,
    /// the seconds of sound it moved on, and the frame at the block's
    /// middle. The number of blocks.
    pub fn analyse(
        &mut self,
        a: &mut Analyser,
        channel: Channel,
        budget: Duration,
        mut each: impl FnMut(&Analyser, f32, u64),
    ) -> usize {
        let n = a.size();
        let hop = self.hop(n);
        let end = self.end();
        let cursor = self.cursor.get_or_insert(end.saturating_sub(n as u64).max(self.start));
        let started = Instant::now();
        let mut blocks = 0;
        while *cursor + n as u64 <= end && (blocks == 0 || started.elapsed() < budget) {
            let from = (*cursor - self.start) as usize * self.channels;
            let frames = &self.history[from..from + n * self.channels];
            self.block.clear();
            self.block.extend(frames.chunks_exact(self.channels).map(|f| mix(f, channel)));
            a.process(&self.block, hop as f32 / self.rate);
            each(a, hop as f32 / self.rate, *cursor + n as u64 / 2);
            *cursor += hop as u64;
            blocks += 1;
        }
        self.backlog = end.saturating_sub(*cursor + n as u64);
        if blocks > 0 {
            let sound = (blocks * hop) as f32 / self.rate;
            let now = started.elapsed().as_secs_f32() / sound;
            self.load = if self.load == 0.0 { now } else { self.load * 0.8 + now * 0.2 };
        }
        blocks
    }

    /// After the FFT size changes to `n`: the next block is the newest `n`
    /// frames (as many as there are), so the new size shows at once.
    pub fn rewind(&mut self, n: usize) {
        if self.cursor.is_some() {
            self.cursor = Some(self.end().saturating_sub(n as u64).max(self.start));
        }
    }

    /// Find the pitch of every window there is, each a hop on from the last
    /// (the tracker's), for at most `budget`. `each` gets each window's pitch
    /// and the frame at its middle. The number of windows. Run after
    /// [`Feed::analyse`]: the backlog becomes the larger of the two.
    pub fn track(
        &mut self,
        t: &mut Tracker,
        channel: Channel,
        budget: Duration,
        mut each: impl FnMut(Pitch, u64),
    ) -> usize {
        let (n, hop) = (t.window(), t.hop());
        let end = self.end();
        let cursor = self.pitch_cursor.get_or_insert(end.saturating_sub(n as u64).max(self.start));
        let started = Instant::now();
        let mut windows = 0;
        while *cursor + n as u64 <= end && (windows == 0 || started.elapsed() < budget) {
            let from = (*cursor - self.start) as usize * self.channels;
            let frames = &self.history[from..from + n * self.channels];
            self.block.clear();
            self.block.extend(frames.chunks_exact(self.channels).map(|f| mix(f, channel)));
            each(t.detect(&self.block), *cursor + n as u64 / 2);
            *cursor += hop as u64;
            windows += 1;
        }
        self.backlog = self.backlog.max(end.saturating_sub(*cursor + n as u64));
        if windows > 0 {
            let sound = (windows * hop) as f32 / self.rate;
            let now = started.elapsed().as_secs_f32() / sound;
            self.pitch_load = if self.pitch_load == 0.0 { now } else { self.pitch_load * 0.8 + now * 0.2 };
        }
        windows
    }

    /// The newest `frames` frames, mono by `channel`, into `out` (zeros
    /// before there are any); then the history kept only as far back as
    /// the cursor and `keep` frames from the newest need.
    pub fn latest(&mut self, frames: usize, channel: Channel, out: &mut Vec<f32>) {
        let have = self.history.len() / self.channels;
        out.clear();
        out.resize(frames.saturating_sub(have), 0.0);
        let from = have.saturating_sub(frames) * self.channels;
        out.extend(self.history[from..].chunks_exact(self.channels).map(|f| mix(f, channel)));
    }

    /// Forget frames before both cursors and the newest `keep`.
    pub fn trim(&mut self, keep: usize) {
        let end = self.end();
        let keep_from =
            end.saturating_sub(keep as u64).min(self.cursor.unwrap_or(end)).min(self.pitch_cursor.unwrap_or(end));
        if keep_from > self.start {
            let drop = (keep_from - self.start) as usize * self.channels;
            self.history.drain(..drop.min(self.history.len()));
            self.start = keep_from;
        }
    }
}

/// One frame's sample for `channel`.
fn mix(f: &[f32], channel: Channel) -> f32 {
    match (channel, f.len()) {
        (_, 1) => f[0],
        (Channel::Mix, _) => (f[0] + f[1]) / 2.0,
        (Channel::Left, _) => f[0],
        (Channel::Right, _) => f[1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use specan_dsp::Window;

    #[test]
    fn every_frame_in_blocks() {
        // The demo, 1 s in: 48000 frames; blocks of 1024 a hop of 512 apart.
        let source = Source::Demo;
        let mut feed = Feed::new(2, 48000.0);
        let mut a = Analyser::new(1024, 48000.0, Window::Hann);
        feed.pull(&source, 0.1, 1024);
        let first = feed.analyse(&mut a, Channel::Mix, Duration::from_secs(10), |_, _, _| {});
        assert_eq!(first, 1, "the newest block first");
        // A second later: every frame since, in hops.
        feed.pull(&source, 1.1, 1024);
        let blocks = feed.analyse(&mut a, Channel::Mix, Duration::from_secs(10), |_, _, _| {});
        assert_eq!(blocks, 48000 / 512, "a second of hops");
        assert!(feed.backlog < 512);
        assert_eq!(feed.lost, 0);
        assert!(feed.load > 0.0);
        feed.trim(2048);
        assert!(feed.history.len() / 2 <= 2048 + 1024);
    }

    #[test]
    fn a_small_budget_leaves_a_backlog() {
        let source = Source::Demo;
        let mut feed = Feed::new(2, 48000.0);
        let mut a = Analyser::new(1024, 48000.0, Window::Hann);
        feed.pull(&source, 0.1, 1024);
        feed.analyse(&mut a, Channel::Mix, Duration::ZERO, |_, _, _| {});
        feed.pull(&source, 2.1, 1024);
        // No time: one block, the rest waits.
        assert_eq!(feed.analyse(&mut a, Channel::Mix, Duration::ZERO, |_, _, _| {}), 1);
        assert!(feed.backlog > 90000, "{}", feed.backlog);
        // Given time, it catches up.
        feed.analyse(&mut a, Channel::Mix, Duration::from_secs(10), |_, _, _| {});
        assert!(feed.backlog < 512);
    }

    #[test]
    fn every_pitch_window_and_trim_keeps_both_cursors() {
        let source = Source::Demo;
        let mut feed = Feed::new(2, 48000.0);
        let mut a = Analyser::new(65536, 48000.0, Window::Hann);
        let mut t = Tracker::new(48000.0);
        feed.pull(&source, 2.0, 65536);
        feed.analyse(&mut a, Channel::Mix, Duration::from_secs(10), |_, _, _| {});
        let mut frames = Vec::new();
        feed.track(&mut t, Channel::Mix, Duration::from_secs(10), |_, f| frames.push(f));
        assert_eq!(frames.len(), 1, "the newest window first");
        feed.pull(&source, 3.0, 65536);
        feed.track(&mut t, Channel::Mix, Duration::from_secs(10), |p, f| {
            // 440 Hz, nudged a little by the demo's sweep and 1 kHz tone.
            assert!(p.voiced() && (1200.0 * (p.hz / 440.0).log2()).abs() < 10.0, "{p:?}");
            frames.push(f);
        });
        // A second of 10 ms hops, none skipped.
        assert_eq!(frames.len(), 1 + 100);
        assert!(frames.windows(2).all(|w| w[1] - w[0] == 480));
        // Trimmed to keep little, what both cursors need is still kept.
        feed.trim(10);
        let start = feed.start;
        assert!(start <= feed.cursor.unwrap() && start <= feed.pitch_cursor.unwrap());
        assert!(feed.pitch_load > 0.0);
    }

    #[test]
    fn latest_pads_with_silence() {
        let mut feed = Feed::new(1, 8.0);
        feed.history = vec![1.0, 2.0];
        let mut out = Vec::new();
        feed.latest(4, Channel::Mix, &mut out);
        assert_eq!(out, [0.0, 0.0, 1.0, 2.0]);
        feed.lose(5);
        assert_eq!((feed.lost, feed.start, feed.history.len()), (3, 5, 0));
    }
}
