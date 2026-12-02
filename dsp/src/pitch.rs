//! The pitch of one voice: the McLeod Pitch Method, as tuners use. Each
//! window's normalised square difference function (NSDF) is worked out by
//! autocorrelation through the FFT; its first high peak is the period. A
//! fundamental quieter than its harmonics (as voices' often are) still has
//! the whole wave's period, so octaves don't jump as the FFT's loudest bin
//! would; and the period is found between samples, to a fraction of a cent.

use crate::{Complex, Fft, db};

/// Lowest and highest pitches looked for, Hz: a bass's low notes to a
/// soprano's high ones.
pub const MIN_HZ: f32 = 60.0;
pub const MAX_HZ: f32 = 1500.0;
/// A window counts as voiced at this clarity (how alike it is one period
/// on, 0 to 1) and level, at least.
pub const VOICED_CLARITY: f32 = 0.8;
pub const VOICED_DB: f32 = -50.0;
/// The first peak this near the highest is the period (lower ones before
/// it are a fraction of it: harmonics).
const PICK: f32 = 0.9;

/// One window's pitch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pitch {
    /// The fundamental, Hz; 0 if no period was found.
    pub hz: f32,
    /// How periodic the window is at that period, 0 to 1.
    pub clarity: f32,
    /// The window's RMS level, dBFS.
    pub level_db: f32,
}

impl Pitch {
    /// Sung (or played): clear enough and loud enough to trust.
    pub fn voiced(&self) -> bool {
        self.hz > 0.0 && self.clarity >= VOICED_CLARITY && self.level_db >= VOICED_DB
    }
}

/// Pitch detection for windows of one size at one rate.
#[derive(Debug, Clone)]
pub struct Tracker {
    rate: f32,
    window: usize,
    hop: usize,
    fft: Fft,
    buf: Vec<Complex>,
    nsdf: Vec<f32>,
}

impl Tracker {
    /// For sound at `rate`: windows of about 43 ms (a power of two, two
    /// periods of the lowest pitch), a new one every 10 ms.
    pub fn new(rate: f32) -> Tracker {
        let window = ((rate * 0.040) as usize).next_power_of_two().max(256);
        let hop = ((rate * 0.010) as usize).max(1);
        Tracker {
            rate,
            window,
            hop,
            fft: Fft::new(window * 2),
            buf: vec![Complex::default(); window * 2],
            nsdf: vec![0.0; window],
        }
    }

    pub fn window(&self) -> usize {
        self.window
    }

    pub fn hop(&self) -> usize {
        self.hop
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// The NSDF of the last window detected, lag by lag (for showing).
    pub fn nsdf(&self) -> &[f32] {
        &self.nsdf
    }

    /// The pitch of `x`, a window's worth of samples.
    pub fn detect(&mut self, x: &[f32]) -> Pitch {
        let w = self.window;
        assert_eq!(x.len(), w);
        let energy: f32 = x.iter().map(|v| v * v).sum();
        let level_db = db((energy / w as f32).sqrt());
        let none = Pitch { hz: 0.0, clarity: 0.0, level_db };
        if energy <= 1e-12 {
            self.nsdf.fill(0.0);
            return none;
        }
        // Autocorrelation r(τ) = Σ x[j] x[j+τ]: zero-padded to twice the
        // window so it doesn't wrap, |X|², back.
        for (b, v) in self.buf.iter_mut().zip(x.iter().chain(std::iter::repeat(&0.0))) {
            *b = Complex::new(*v, 0.0);
        }
        self.fft.forward(&mut self.buf);
        for b in self.buf.iter_mut() {
            *b = Complex::new(b.norm_sqr(), 0.0);
        }
        self.fft.inverse(&mut self.buf);
        // m(τ) = Σ x[j]² + x[j+τ]² over the overlap, shrinking as τ grows.
        let mut m = 2.0 * energy;
        for tau in 0..w {
            if tau > 0 {
                m -= x[tau - 1] * x[tau - 1] + x[w - tau] * x[w - tau];
            }
            self.nsdf[tau] = if m > 1e-12 { 2.0 * self.buf[tau].re / m } else { 0.0 };
        }
        let (lo, hi) = ((self.rate / MAX_HZ).floor() as usize, ((self.rate / MIN_HZ).ceil() as usize).min(w - 2));
        // Key maxima: the highest of each run above zero, after the first
        // fall below it (lag 0 is always 1).
        let n = &self.nsdf;
        let mut keys: Vec<usize> = Vec::new();
        let mut tau = 1;
        while tau < hi && n[tau] > 0.0 {
            tau += 1;
        }
        let mut best: Option<usize> = None;
        while tau <= hi {
            if n[tau] > 0.0 {
                if best.is_none_or(|b| n[tau] > n[b]) {
                    best = Some(tau);
                }
            } else if let Some(b) = best.take() {
                keys.push(b);
            }
            tau += 1;
        }
        keys.extend(best);
        keys.retain(|&k| k >= lo.max(1) && k + 1 < w);
        let Some(top) = keys.iter().map(|&k| n[k]).reduce(f32::max) else { return none };
        let Some(&k) = keys.iter().find(|&&k| n[k] >= PICK * top) else { return none };
        // Between lags, by a parabola through the three about the peak.
        let (a, b, c) = (n[k - 1], n[k], n[k + 1]);
        let den = a - 2.0 * b + c;
        let off = if den.abs() > 1e-9 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
        let clarity = (b - 0.25 * (a - c) * off).min(1.0);
        Pitch { hz: self.rate / (k as f32 + off), clarity, level_db }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::{Note, hz_of};

    const RATE: f32 = 48000.0;

    fn tone(hz: f32, harmonics: &[f32], at: usize, len: usize) -> Vec<f32> {
        (at..at + len)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                harmonics
                    .iter()
                    .enumerate()
                    .map(|(h, a)| a * (std::f64::consts::TAU * hz as f64 * (h + 1) as f64 * t).sin() as f32)
                    .sum()
            })
            .collect()
    }

    fn cents(a: f32, b: f32) -> f32 {
        1200.0 * (a / b).log2()
    }

    #[test]
    fn sines_to_a_cent() {
        let mut t = Tracker::new(RATE);
        assert_eq!((t.window(), t.hop()), (2048, 480));
        for midi in [40.0, 52.0, 57.3, 60.0, 69.0, 76.6, 84.0, 90.0] {
            let hz = hz_of(midi, 440.0);
            for at in [0, 777, 5000] {
                let p = t.detect(&tone(hz, &[0.5], at, 2048));
                assert!(p.voiced(), "{hz} Hz: {p:?}");
                assert!(cents(p.hz, hz).abs() < 1.0, "{hz} Hz read {} ({} cents)", p.hz, cents(p.hz, hz));
            }
        }
    }

    #[test]
    fn a_weak_fundamental_keeps_its_octave() {
        let mut t = Tracker::new(RATE);
        // A sawtooth's harmonics, and a voice's: the fundamental 20 dB under
        // the second.
        let saw: Vec<f32> = (1..=12).map(|h| 0.3 / h as f32).collect();
        let voice = [0.1, 1.0, 0.6, 0.4, 0.3, 0.15, 0.1];
        for hz in [110.0, 196.0, 261.63, 440.0] {
            for h in [&saw[..], &voice[..]] {
                let p = t.detect(&tone(hz, h, 100, 2048));
                assert!(p.voiced() && cents(p.hz, hz).abs() < 1.0, "{hz}: {p:?}");
            }
        }
        let n = Note::from_hz(t.detect(&tone(220.0, &voice, 0, 2048)).hz, 440.0);
        assert_eq!(n.name(), "A3");
    }

    #[test]
    fn noise_and_silence_are_unvoiced() {
        let mut t = Tracker::new(RATE);
        assert!(!t.detect(&[0.0; 2048]).voiced());
        let mut x = 1u64;
        let noise: Vec<f32> = (0..2048)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
            })
            .collect();
        assert!(!t.detect(&noise).voiced(), "{:?}", t.detect(&noise));
        // Too quiet to trust, however clear.
        assert!(!t.detect(&tone(440.0, &[0.002], 0, 2048)).voiced());
    }
}
