//! An oscilloscope's trigger: where a periodic signal rises through zero,
//! so each sweep starts at the same point of the wave and it stands still.

/// The latest rising zero crossing in `x` that leaves `span` samples after
/// it, as a fractional index (between the two samples either side of
/// zero), or `None` if the signal doesn't cross (silence, or an offset).
///
/// It arms when the signal falls below `-hysteresis` and fires on the next
/// rise through zero, so noise riding on a slow wave doesn't trigger it
/// twice.
pub fn rising_edge(x: &[f32], span: usize, hysteresis: f32) -> Option<f32> {
    let last = x.len().checked_sub(span)?;
    let h = hysteresis.max(0.0);
    let mut armed = false;
    let mut found = None;
    for i in 1..=last {
        if x[i - 1] < -h {
            armed = true;
        }
        if armed && x[i - 1] < 0.0 && x[i] >= 0.0 {
            let frac = -x[i - 1] / (x[i] - x[i - 1]);
            found = Some((i - 1) as f32 + frac);
            armed = false;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(n: usize, period: f32, phase: f32) -> Vec<f32> {
        (0..n).map(|i| (std::f32::consts::TAU * (i as f32 / period) + phase).sin()).collect()
    }

    #[test]
    fn finds_the_latest_crossing_with_room_after_it() {
        // Crossings at 0, 40, 80, 120, ...; room for 100 after: the one at 80.
        let x = sine(200, 40.0, 0.0);
        let t = rising_edge(&x, 100, 0.1).unwrap();
        assert!((t - 80.0).abs() < 0.01, "{t}");
        // Between samples: a quarter of a sample late.
        let x = sine(200, 40.0, -std::f32::consts::TAU * 0.25 / 40.0);
        let t = rising_edge(&x, 100, 0.1).unwrap();
        assert!((t - 80.25).abs() < 0.01, "{t}");
    }

    #[test]
    fn none_without_a_crossing() {
        assert_eq!(rising_edge(&[0.0; 100], 10, 0.01), None);
        assert_eq!(rising_edge(&[0.5; 100], 10, 0.01), None, "an offset never crosses");
        assert_eq!(rising_edge(&[0.0; 5], 10, 0.01), None, "shorter than the span");
    }

    #[test]
    fn hysteresis_ignores_noise_at_zero() {
        // A slow ramp up through zero with a wobble near it: one trigger,
        // the first rise, not the wobble's.
        let x = [-1.0, -0.5, -0.01, 0.01, -0.01, 0.01, 0.5, 1.0, 1.0, 1.0];
        let t = rising_edge(&x, 2, 0.1).unwrap();
        assert!((t - 2.5).abs() < 0.01, "{t}");
    }
}
