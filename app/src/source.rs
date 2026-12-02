//! Where the sound comes from: a source on the sound server (through the
//! `audio` crate, recorded in the background), a WAV file played in time
//! (looping, silently), or the demo signal, made up as it is wanted.

use std::time::Instant;

use audio::{Client, Gap, Spec, Tap, Wav};

use crate::Result;

/// The rate asked of the server; it converts whatever the device runs at.
const RATE: u32 = 48000;
/// Frames the server sends at a time: 5 ms at 48 kHz.
const FRAGMENT: u32 = 240;
/// Seconds of sound kept: the largest FFT (65536 frames, 1.4 s) and a
/// backlog of over two seconds more before anything is lost.
const KEEP: f32 = 4.0;

#[derive(Debug)]
pub enum Source {
    Live {
        tap: Tap,
        label: String,
    },
    File {
        name: String,
        wav: Wav,
    },
    Demo,
    /// A made-up singer: a phrase of notes, some off pitch.
    Voice,
}

impl Source {
    /// `name`: `monitor` (what the default sink plays), `mic` (the default
    /// source), or a source's name from `--list`.
    pub fn live(name: &str) -> Result<Source> {
        // Which source that is, and what the server calls it for people.
        let mut client = Client::connect("specan")?;
        let info = client.server_info()?;
        let device = match name {
            "monitor" => info.default_sink.map(|s| format!("{s}.monitor")),
            "mic" | "default" => info.default_source,
            n => Some(n.to_string()),
        };
        let device = device.ok_or("the sound server has no default device")?;
        let sources = client.sources()?;
        let Some(found) = sources.iter().find(|d| d.name == device) else {
            return Err(format!("no source {device}; specan --list lists them").into());
        };
        let label = found.description.clone();
        let stream = Client::connect("specan")?.record(Some(&device), Spec { rate: RATE, channels: 2 }, FRAGMENT)?;
        Ok(Source::Live { tap: Tap::start(stream, KEEP)?, label })
    }

    pub fn file(path: &std::path::Path) -> Result<Source> {
        let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let wav = Wav::parse(&data).map_err(|e| format!("{}: {e}", path.display()))?;
        if wav.samples.is_empty() {
            return Err(format!("{}: no sound in it", path.display()).into());
        }
        let name = path.file_name().map_or("file".into(), |n| n.to_string_lossy().into_owned());
        Ok(Source::File { name, wav })
    }

    pub fn spec(&self) -> Spec {
        match self {
            Source::Live { tap, .. } => tap.spec(),
            Source::File { wav, .. } => wav.spec,
            Source::Demo | Source::Voice => Spec { rate: RATE, channels: 2 },
        }
    }

    /// What it is, for the display.
    pub fn name(&self) -> String {
        match self {
            Source::Live { label, .. } => label.clone(),
            Source::File { name, .. } => name.clone(),
            Source::Demo => "demo signal".into(),
            Source::Voice => "demo voice".into(),
        }
    }

    /// Why it stopped, if it has.
    pub fn error(&self) -> Option<String> {
        match self {
            Source::Live { tap, .. } => tap.error(),
            _ => None,
        }
    }

    /// Frames there are so far, `t` seconds in: the number of the next to
    /// come. Live, as recorded; a file or the demo, by the clock.
    pub fn total(&self, t: f64) -> u64 {
        match self {
            Source::Live { tap, .. } => tap.total(),
            _ => (t.max(0.0) * self.spec().rate as f64) as u64,
        }
    }

    /// Frames that can be lost: those older than this when there are `total`
    /// (live, those the ring has overwritten; never for the others).
    pub fn oldest(&self, total: u64) -> u64 {
        match self {
            Source::Live { tap, .. } => total.saturating_sub(tap.capacity() as u64),
            _ => 0,
        }
    }

    /// Frames `from` to `from + frames`, interleaved, into `out`.
    pub fn read(&self, from: u64, frames: usize, out: &mut Vec<f32>) -> std::result::Result<(), Gap> {
        match self {
            Source::Live { tap, .. } => tap.read(from, frames, out),
            Source::File { wav, .. } => {
                let ch = wav.spec.channels as usize;
                let len = (wav.samples.len() / ch) as u64;
                out.clear();
                // Looping, round the file.
                for f in from..from + frames as u64 {
                    let i = (f % len) as usize * ch;
                    out.extend(&wav.samples[i..i + ch]);
                }
                Ok(())
            }
            Source::Demo => {
                out.clear();
                for f in from..from + frames as u64 {
                    let (l, r) = demo(f);
                    out.extend([l, r]);
                }
                Ok(())
            }
            Source::Voice => {
                out.clear();
                for f in from..from + frames as u64 {
                    let s = voice(f);
                    out.extend([s, s]);
                }
                Ok(())
            }
        }
    }
}

/// The demo signal at frame `n`: a 440 Hz tone at -6 dBFS with its
/// harmonics falling away, 1 kHz at -20 on the left, a tone sweeping
/// 200 Hz to 12 kHz every 8 s at -30, and a noise floor near -90.
fn demo(n: u64) -> (f32, f32) {
    use std::f64::consts::TAU;
    let t = n as f64 / RATE as f64;
    let mut s = 0.0;
    for (h, amp) in [(1.0, 0.5), (2.0, 0.05), (3.0, 0.02), (4.0, 0.005), (5.0, 0.002)] {
        s += amp * (TAU * 440.0 * h * t).sin();
    }
    // The sweep, exponential in frequency: its phase is the integral.
    let (f0, f1, period) = (200.0f64, 12000.0f64, 8.0);
    let k = (f1 / f0).ln() / period;
    let ts = t % period;
    s += 0.0316 * (TAU * f0 * ((k * ts).exp() - 1.0) / k).sin();
    // White noise from a hash of the frame number.
    let mut x = n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 29;
    let noise = (x >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
    s += 0.003 * noise;
    let left = s + 0.1 * (TAU * 1000.0 * t).sin();
    (left as f32, s as f32)
}

/// The voice demo's phrase: MIDI notes, and how far off each is sung in
/// cents (A4 = 440). Each is sung [`NOTE`] seconds, then [`REST`] silent.
pub const PHRASE: [(i32, f32); 8] =
    [(57, 0.0), (59, 6.0), (61, -18.0), (62, 0.0), (64, 30.0), (62, -8.0), (59, 14.0), (57, -35.0)];
pub const NOTE: f64 = 0.9;
pub const REST: f64 = 0.2;

/// The voice demo at frame `n`: a vowel's harmonics over a fundamental 20 dB
/// under the second (as voices often are), with vibrato (5.5 Hz, ±12¢),
/// faded in and out, a little noise between.
fn voice(n: u64) -> f32 {
    use std::f64::consts::TAU;
    let t = n as f64 / RATE as f64;
    let slot = NOTE + REST;
    let into = t % slot;
    let mut s = 0.0;
    if into < NOTE {
        let (midi, cents) = PHRASE[(t / slot) as usize % PHRASE.len()];
        let hz = 440.0 * 2f64.powf((midi as f64 - 69.0 + cents as f64 / 100.0) / 12.0);
        // Frequency hz (1 + d sin 2πvt): the phase is its integral.
        let (v, d) = (5.5, 2f64.powf(12.0 / 1200.0) - 1.0);
        let phase = TAU * hz * (into + d * (1.0 - (TAU * v * into).cos()) / (TAU * v));
        let env = (into / 0.04).min(1.0) * ((NOTE - into) / 0.06).min(1.0);
        for (h, a) in [0.1, 1.0, 0.6, 0.4, 0.3, 0.15, 0.1].iter().enumerate() {
            s += env * 0.12 * a * (phase * (h + 1) as f64).sin();
        }
    }
    let mut x = n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 29;
    s += 0.001 * ((x >> 11) as f64 / (1u64 << 53) as f64 - 0.5);
    s as f32
}

/// Time since the program started, the clock of files and the demo.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    start: Instant,
    /// Where it was when it started, in seconds.
    from: f64,
}

impl Clock {
    pub fn new(from: f64) -> Clock {
        Clock { start: Instant::now(), from }
    }

    pub fn now(&self) -> f64 {
        self.from + self.start.elapsed().as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_loop() {
        let wav = Wav { spec: Spec { rate: 4, channels: 1 }, samples: vec![0.0, 1.0, 2.0, 3.0] };
        let s = Source::File { name: "f".into(), wav };
        let mut out = Vec::new();
        assert_eq!(s.total(1.5), 6);
        s.read(3, 3, &mut out).unwrap(); // frames 3, 4, 5: round the file
        assert_eq!(out, [3.0, 0.0, 1.0]);
        assert_eq!(s.oldest(100), 0, "a file loses nothing");
    }

    #[test]
    fn the_voice_demo_is_sung_as_written() {
        use crate::voice::Voice;
        use specan_dsp::pitch::Tracker;
        let mut t = Tracker::new(RATE as f32);
        let mut v = Voice::new(440.0);
        let (w, hop) = (t.window(), t.hop());
        let slot = ((NOTE + REST) * RATE as f64) as usize;
        let samples: Vec<f32> = (0..(slot * PHRASE.len()) as u64).map(voice).collect();
        let mut at = 0;
        while at + w <= samples.len() {
            v.push(t.detect(&samples[at..at + w]), (at + w / 2) as f64 / RATE as f64);
            at += hop;
        }
        v.push(t.detect(&vec![0.0; w]), 99.0);
        let sung: Vec<(i32, f32)> = v.notes.iter().map(|s| (s.midi, s.mean)).collect();
        assert_eq!(sung.len(), PHRASE.len(), "{sung:?}");
        for ((m, c), (pm, pc)) in sung.iter().zip(PHRASE) {
            assert_eq!(*m, pm);
            assert!((c - pc).abs() < 2.0, "{m}: {c} for {pc}");
        }
    }
}
