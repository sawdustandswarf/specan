//! Blocks of samples into a spectrum: windowed, transformed, scaled so a
//! full-scale sine reads 0 dBFS at its frequency, averaged over time in
//! power, with each bin's peak held and let fall.

use crate::{Complex, Fft, Window, db};

/// The strongest component: its frequency, between bins by a parabola
/// through the three around it, and level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    pub hz: f32,
    pub db: f32,
}

#[derive(Debug, Clone)]
pub struct Analyser {
    rate: f32,
    fft: Fft,
    window: Window,
    coefficients: Vec<f32>,
    /// Amplitude per unit of |X[k]|: 2 / Σw, so a sine's bin is its amplitude.
    scale: f32,
    buf: Vec<Complex>,
    /// Averaged power per bin, n/2 + 1 of them.
    power: Vec<f32>,
    /// The averaged power in dB, and the peaks held.
    spectrum: Vec<f32>,
    held: Vec<f32>,
    /// The averaging time constant, seconds; 0 for none.
    pub average: f32,
    /// How fast held peaks fall, dB a second.
    pub fall: f32,
    fresh: bool,
}

/// The floor everything starts from and nothing reads below.
pub const FLOOR_DB: f32 = -200.0;

impl Analyser {
    /// For blocks of `size` samples (a power of two) at `rate` per second.
    pub fn new(size: usize, rate: f32, window: Window) -> Analyser {
        let bins = size / 2 + 1;
        let mut a = Analyser {
            rate,
            fft: Fft::new(size),
            window,
            coefficients: Vec::new(),
            scale: 0.0,
            buf: vec![Complex::default(); size],
            power: vec![0.0; bins],
            spectrum: vec![FLOOR_DB; bins],
            held: vec![FLOOR_DB; bins],
            average: 0.1,
            fall: 20.0,
            fresh: true,
        };
        a.set_window(window);
        a
    }

    pub fn size(&self) -> usize {
        self.fft.len()
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    pub fn window(&self) -> Window {
        self.window
    }

    pub fn set_window(&mut self, w: Window) {
        self.window = w;
        self.coefficients = w.coefficients(self.size());
        self.scale = 2.0 / self.coefficients.iter().sum::<f32>();
        self.fresh = true;
    }

    /// The frequency of bin `k`.
    pub fn bin_hz(&self, k: f32) -> f32 {
        k * self.rate / self.size() as f32
    }

    /// The bin of frequency `hz` (fractional).
    pub fn hz_bin(&self, hz: f32) -> f32 {
        hz * self.size() as f32 / self.rate
    }

    /// The averaged spectrum in dBFS, bin by bin from 0 Hz to half the rate.
    pub fn spectrum(&self) -> &[f32] {
        &self.spectrum
    }

    /// Each bin's highest level lately, falling at [`Analyser::fall`].
    pub fn held(&self) -> &[f32] {
        &self.held
    }

    /// Forget the averages and the held peaks.
    pub fn reset(&mut self) {
        self.fresh = true;
        self.held.fill(FLOOR_DB);
    }

    /// Take the newest block, `size` samples (mono), `dt` seconds after the
    /// last.
    pub fn process(&mut self, samples: &[f32], dt: f32) {
        assert_eq!(samples.len(), self.size());
        for ((b, &s), &w) in self.buf.iter_mut().zip(samples).zip(&self.coefficients) {
            *b = Complex::new(s * w, 0.0);
        }
        self.fft.forward(&mut self.buf);
        // Averaging by a time constant, so it doesn't depend on the frame rate.
        let keep = if self.fresh || self.average <= 0.0 { 0.0 } else { (-dt.max(0.0) / self.average).exp() };
        let fall = self.fall * dt.max(0.0);
        let last = self.power.len() - 1;
        for (k, p) in self.power.iter_mut().enumerate() {
            // DC and Nyquist have no mirror image: half the scale.
            let s = if k == 0 || k == last { self.scale / 2.0 } else { self.scale };
            let now = self.buf[k].norm_sqr() * s * s;
            *p = now + (*p - now) * keep;
            let d = db(p.sqrt());
            self.spectrum[k] = d;
            self.held[k] = d.max(self.held[k] - fall);
        }
        self.fresh = false;
    }

    /// The strongest component above `min_hz`.
    pub fn peak(&self, min_hz: f32) -> Option<Peak> {
        let s = &self.spectrum;
        let start = (self.hz_bin(min_hz).ceil() as usize).max(1);
        let k = (start..s.len().saturating_sub(1)).max_by(|&a, &b| s[a].total_cmp(&s[b]))?;
        let (a, b, c) = (s[k - 1], s[k], s[k + 1]);
        let den = a - 2.0 * b + c;
        let off = if den.abs() > 1e-9 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
        // A flat top's bin already reads the level; others peak between bins.
        let level = if self.window == Window::FlatTop { b } else { b - 0.25 * (a - c) * off };
        Some(Peak { hz: self.bin_hz(k as f32 + off), db: level })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(n: usize, rate: f32, hz: f32, amp: f32) -> Vec<f32> {
        (0..n).map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / rate).sin()).collect()
    }

    #[test]
    fn a_sine_reads_its_level() {
        let (n, rate) = (4096, 48000.0);
        let mut a = Analyser::new(n, rate, Window::Hann);
        // On a bin: exact with any window.
        let hz = a.bin_hz(100.0);
        a.process(&sine(n, rate, hz, 0.5), 0.0);
        let p = a.peak(20.0).unwrap();
        assert!((p.db - db(0.5)).abs() < 0.05, "{p:?}");
        assert!((p.hz - hz).abs() < 1.0, "{p:?}");
        // Between bins: the flat top holds the level.
        a.set_window(Window::FlatTop);
        let hz = a.bin_hz(200.5);
        a.process(&sine(n, rate, hz, 1.0), 0.0);
        let p = a.peak(20.0).unwrap();
        assert!(p.db.abs() < 0.05, "{p:?}");
        assert!((p.hz - hz).abs() < 3.0, "{p:?} {hz}");
        // Leakage far from the tone is low with Blackman-Harris.
        a.set_window(Window::BlackmanHarris);
        a.process(&sine(n, rate, 1000.3, 1.0), 0.0);
        assert!(a.spectrum()[a.hz_bin(5000.0) as usize] < -90.0);
    }

    #[test]
    fn averages_and_holds() {
        let (n, rate) = (1024, 48000.0);
        let mut a = Analyser::new(n, rate, Window::Hann);
        a.average = 1.0;
        let tone = sine(n, rate, a.bin_hz(50.0), 1.0);
        a.process(&tone, 0.1);
        let k = 50;
        assert!(a.spectrum()[k].abs() < 0.1);
        // Silence: the average falls slowly, the held peak stays then falls.
        a.process(&vec![0.0; n], 0.1);
        assert!(a.spectrum()[k] < -0.1 && a.spectrum()[k] > -1.0, "{}", a.spectrum()[k]);
        assert_eq!(a.held()[k], a.spectrum()[k], "falling 2 dB in 0.1 s, it meets the average");
        let from = a.held()[k];
        a.average = 0.0;
        for _ in 0..10 {
            a.process(&vec![0.0; n], 0.1);
        }
        assert!(a.spectrum()[k] <= FLOOR_DB + 1.0);
        assert!((a.held()[k] - (from - 20.0)).abs() < 0.01, "fell 20 dB/s for a second: {}", a.held()[k]);
    }
}
