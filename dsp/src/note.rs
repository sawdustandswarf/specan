//! Notes of equal temperament: which a frequency is nearest, how far off
//! in cents (hundredths of a semitone), and their names.

/// Names of the twelve notes from C, sharps for the black keys (# not ♯:
/// fonts have it).
const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// A frequency as a note: the nearest MIDI note number (69 is A4) and how
/// far from it, in cents, -50 to +50.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    pub midi: i32,
    pub cents: f32,
}

impl Note {
    /// The nearest note to `hz`, with A4 at `a4` Hz.
    pub fn from_hz(hz: f32, a4: f32) -> Note {
        let m = midi_of(hz, a4);
        let midi = m.round() as i32;
        Note { midi, cents: (m - midi as f32) * 100.0 }
    }

    pub fn name(&self) -> String {
        name(self.midi)
    }
}

/// A frequency as a fractional MIDI note number.
pub fn midi_of(hz: f32, a4: f32) -> f32 {
    69.0 + 12.0 * (hz.max(1e-6) / a4).log2()
}

/// The frequency of MIDI note `midi` (fractional), with A4 at `a4` Hz.
pub fn hz_of(midi: f32, a4: f32) -> f32 {
    a4 * 2f32.powf((midi - 69.0) / 12.0)
}

/// "A4", "C#3": the note and its octave (C4 is middle C, MIDI 60).
pub fn name(midi: i32) -> String {
    let octave = midi.div_euclid(12) - 1;
    format!("{}{octave}", NAMES[midi.rem_euclid(12) as usize])
}

/// What singing is measured against. Only the nearest semitone for now; a
/// key and scale (the nearest note of the scale) is to come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reference {
    #[default]
    Semitone,
}

impl Reference {
    /// The note `hz` is aimed at, and how far off it is.
    pub fn target(self, hz: f32, a4: f32) -> Note {
        match self {
            Reference::Semitone => Note::from_hz(hz, a4),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_cents() {
        let a = Note::from_hz(440.0, 440.0);
        assert_eq!((a.midi, a.name()), (69, "A4".to_string()));
        assert!(a.cents.abs() < 1e-3);
        let c = Note::from_hz(261.6256, 440.0);
        assert_eq!(c.name(), "C4");
        // B3 and C4 either side of the octave's turn.
        assert_eq!(name(59), "B3");
        assert_eq!(name(61), "C#4");
        assert_eq!(name(0), "C-1");
        // 446 Hz: 23.4 cents sharp of A4.
        let n = Note::from_hz(446.0, 440.0);
        assert_eq!(n.midi, 69);
        assert!((n.cents - 23.45).abs() < 0.1, "{}", n.cents);
        // Just under halfway to A♯: still A, nearly -50 the other way past it.
        let n = Note::from_hz(hz_of(69.49, 440.0), 440.0);
        assert_eq!(n.midi, 69);
        let n = Note::from_hz(hz_of(69.51, 440.0), 440.0);
        assert_eq!((n.midi, n.name()), (70, "A#4".to_string()));
        assert!((n.cents + 49.0).abs() < 0.1);
        // Another tuning: A4 = 432.
        assert!(Note::from_hz(432.0, 432.0).cents.abs() < 1e-3);
        assert!((Note::from_hz(440.0, 432.0).cents - 31.8).abs() < 0.1);
        assert!((hz_of(60.0, 440.0) - 261.6256).abs() < 0.01);
    }
}
