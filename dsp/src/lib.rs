//! `specan-dsp`: the sums of a spectrum analyser, our own. An FFT
//! (radix 2), windows with their gains, an [`Analyser`] that turns
//! blocks of samples into a spectrum in dBFS, averaged, with peaks held,
//! an oscilloscope's [`trigger`], and a voice's [`pitch`] as a [`note`].

mod analyser;
mod fft;
pub mod note;
pub mod pitch;
pub mod trigger;
mod window;

pub use analyser::{Analyser, Peak};
pub use fft::{Complex, Fft};
pub use window::Window;

/// Decibels of an amplitude (1.0 is 0 dB), floored at -200.
pub fn db(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-10).log10()
}
