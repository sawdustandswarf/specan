//! The fast Fourier transform: radix 2, decimation in time, in place, its
//! twiddles and bit reversal worked out once for a size.

use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Complex {
    pub re: f32,
    pub im: f32,
}

impl Complex {
    pub const fn new(re: f32, im: f32) -> Complex {
        Complex { re, im }
    }

    pub fn norm_sqr(self) -> f32 {
        self.re * self.re + self.im * self.im
    }

    fn mul(self, o: Complex) -> Complex {
        Complex::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
}

/// An FFT of one size, a power of two.
#[derive(Debug, Clone)]
pub struct Fft {
    n: usize,
    /// e^(-2πik/n) for k < n/2.
    twiddles: Vec<Complex>,
    /// Where each index goes, bit-reversed.
    reversed: Vec<u32>,
}

impl Fft {
    /// An FFT of `n` points; `n` a power of two, at least 2.
    pub fn new(n: usize) -> Fft {
        assert!(n >= 2 && n.is_power_of_two(), "FFT size {n}: a power of two");
        let twiddles = (0..n / 2)
            .map(|k| {
                let a = -TAU * k as f64 / n as f64;
                Complex::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        let bits = n.trailing_zeros();
        let reversed = (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect();
        Fft { n, twiddles, reversed }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// The forward transform of `x`, in place: X[k] = Σ x[j] e^(-2πijk/n).
    pub fn forward(&self, x: &mut [Complex]) {
        assert_eq!(x.len(), self.n);
        for (i, &r) in self.reversed.iter().enumerate() {
            let r = r as usize;
            if i < r {
                x.swap(i, r);
            }
        }
        let mut len = 2;
        while len <= self.n {
            let half = len / 2;
            let step = self.n / len;
            for block in x.chunks_exact_mut(len) {
                let (lo, hi) = block.split_at_mut(half);
                for (k, (a, b)) in lo.iter_mut().zip(hi.iter_mut()).enumerate() {
                    let t = b.mul(self.twiddles[k * step]);
                    *b = Complex::new(a.re - t.re, a.im - t.im);
                    *a = Complex::new(a.re + t.re, a.im + t.im);
                }
            }
            len *= 2;
        }
    }

    /// The inverse transform of `x`, in place: x[j] = (1/n) Σ X[k] e^(2πijk/n),
    /// by the forward transform of the conjugate.
    pub fn inverse(&self, x: &mut [Complex]) {
        for v in x.iter_mut() {
            v.im = -v.im;
        }
        self.forward(x);
        let scale = 1.0 / self.n as f32;
        for v in x.iter_mut() {
            *v = Complex::new(v.re * scale, -v.im * scale);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The transform by its definition, to check the fast one by.
    fn slow(x: &[Complex]) -> Vec<Complex> {
        let n = x.len();
        (0..n)
            .map(|k| {
                let mut s = (0.0f64, 0.0f64);
                for (j, v) in x.iter().enumerate() {
                    let a = -TAU * (j * k) as f64 / n as f64;
                    s.0 += v.re as f64 * a.cos() - v.im as f64 * a.sin();
                    s.1 += v.re as f64 * a.sin() + v.im as f64 * a.cos();
                }
                Complex::new(s.0 as f32, s.1 as f32)
            })
            .collect()
    }

    #[test]
    fn inverse_undoes_forward() {
        let x: Vec<Complex> = (0..64).map(|i| Complex::new((i % 7) as f32 - 3.0, (i % 5) as f32)).collect();
        let mut y = x.clone();
        let f = Fft::new(64);
        f.forward(&mut y);
        f.inverse(&mut y);
        for (a, b) in x.iter().zip(&y) {
            assert!((a.re - b.re).abs() < 1e-4 && (a.im - b.im).abs() < 1e-4);
        }
    }

    #[test]
    fn matches_the_definition() {
        for n in [2, 4, 8, 64, 256] {
            let x: Vec<Complex> =
                (0..n).map(|i| Complex::new(((i * 7 + 3) % 11) as f32 - 5.0, ((i * 5) % 7) as f32 - 3.0)).collect();
            let mut fast = x.clone();
            Fft::new(n).forward(&mut fast);
            for (a, b) in fast.iter().zip(slow(&x)) {
                assert!((a.re - b.re).abs() < 1e-3 && (a.im - b.im).abs() < 1e-3, "n={n}: {a:?} {b:?}");
            }
        }
    }
}
