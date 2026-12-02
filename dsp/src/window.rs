//! Windows: what each block of samples is shaped by before its FFT, to keep
//! a tone's energy in the bins near it (leakage), and their gains, to read
//! a tone's level right whatever the window.

use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Window {
    /// None: the sharpest peaks, the worst leakage.
    Rectangular,
    /// The usual choice: good leakage, a narrow peak.
    #[default]
    Hann,
    /// Four terms: leakage down below -92 dB, for a wide dynamic range.
    BlackmanHarris,
    /// A flat top: a tone's level within 0.01 dB wherever it falls between
    /// bins, for measuring; wide peaks.
    FlatTop,
}

impl Window {
    pub const ALL: [Window; 4] = [Window::Rectangular, Window::Hann, Window::BlackmanHarris, Window::FlatTop];

    pub fn name(self) -> &'static str {
        match self {
            Window::Rectangular => "rectangular",
            Window::Hann => "Hann",
            Window::BlackmanHarris => "Blackman-Harris",
            Window::FlatTop => "flat top",
        }
    }

    /// The next, in [`Window::ALL`]'s order, round.
    pub fn next(self) -> Window {
        let i = Window::ALL.iter().position(|&w| w == self).unwrap_or(0);
        Window::ALL[(i + 1) % Window::ALL.len()]
    }

    /// Its cosine series' coefficients.
    fn terms(self) -> &'static [f64] {
        match self {
            Window::Rectangular => &[1.0],
            Window::Hann => &[0.5, 0.5],
            Window::BlackmanHarris => &[0.35875, 0.48829, 0.14128, 0.01168],
            Window::FlatTop => &[0.215_578_95, 0.416_631_58, 0.277_263_158, 0.083_578_947, 0.006_947_368],
        }
    }

    /// `n` coefficients, periodic (as for spectra: the FFT treats the
    /// block as repeating).
    pub fn coefficients(self, n: usize) -> Vec<f32> {
        let t = self.terms();
        (0..n)
            .map(|i| {
                let x = TAU * i as f64 / n as f64;
                let mut v = 0.0;
                for (k, a) in t.iter().enumerate() {
                    let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
                    v += sign * a * (k as f64 * x).cos();
                }
                v as f32
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes() {
        let h = Window::Hann.coefficients(8);
        assert!(h[0].abs() < 1e-6 && (h[4] - 1.0).abs() < 1e-6);
        assert!(Window::Rectangular.coefficients(4).iter().all(|&v| v == 1.0));
        let f = Window::FlatTop.coefficients(64);
        assert!((f[32] - 1.0).abs() < 1e-3, "{}", f[32]);
        assert_eq!(Window::FlatTop.next(), Window::Rectangular);
    }
}
