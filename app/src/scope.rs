//! The time plot under the spectrum: the same samples as a waveform, an
//! oscilloscope's sweep. Its trigger, as a scope's: auto (from a rising
//! edge through zero, so a steady wave stands still, free-running when
//! nothing crosses), normal (only from an edge, the last sweep held
//! between), or off (always the newest samples). Many samples to a pixel
//! column are drawn as the band from their least to their most; few, as a
//! line through them.

use std::time::{Duration, Instant};

use specan_dsp::trigger;
use view2dplus_vector::{Align, Canvas, Font, Path, Pt, Rect, Stroke};

use crate::view::{ink, nice_step, tag};

/// Sweeps, in milliseconds.
const SPANS: [f32; 9] = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0];
/// Vertical gains: 1 shows full scale, ±1.
const GAINS: [f32; 10] = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0];
/// Auto gain fills this much of the half height at most.
const HEADROOM: f32 = 0.9;
/// Auto gain rises only after the wave has been this long small enough.
const RISE_AFTER: Duration = Duration::from_secs(1);

/// When a sweep starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Trigger {
    /// From a rising edge when there is one, else the newest samples.
    #[default]
    Auto,
    /// Only from a rising edge; without one, the last sweep stays.
    Normal,
    /// Never: always the newest samples, rolling.
    Off,
}

impl Trigger {
    pub fn name(self) -> &'static str {
        match self {
            Trigger::Auto => "auto",
            Trigger::Normal => "normal",
            Trigger::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Option<Trigger> {
        match s {
            "auto" => Some(Trigger::Auto),
            "normal" => Some(Trigger::Normal),
            "off" | "free" => Some(Trigger::Off),
            _ => None,
        }
    }

    fn next(self) -> Trigger {
        match self {
            Trigger::Auto => Trigger::Normal,
            Trigger::Normal => Trigger::Off,
            Trigger::Off => Trigger::Auto,
        }
    }
}

/// What the last sweep was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// From a trigger.
    Triggered,
    /// The newest samples, untriggered.
    Free,
    /// Normal, waiting for a trigger: the last triggered sweep (if any).
    Waiting,
}

#[derive(Debug)]
pub struct Scope {
    pub trigger: Trigger,
    /// The sweep, ms.
    pub span: f32,
    pub gain: f32,
    /// The gain chosen by the wave's size: down at once when it grows (no
    /// clipping), up a second after it shrinks (no flicker).
    pub auto_gain: bool,
    /// Since when the gain could have gone up.
    rise_since: Option<Instant>,
    /// Where it was drawn last, for the mouse.
    pub rect: Option<Rect>,
    state: State,
    /// Normal's last triggered sweep: samples from just before the trigger,
    /// and where in them it was.
    held: Vec<f32>,
    held_start: f32,
    /// The samples' rate.
    rate: f32,
}

impl Scope {
    /// For samples at `rate` a second.
    pub fn new(rate: f32) -> Scope {
        Scope {
            trigger: Trigger::Auto,
            span: 20.0,
            gain: 1.0,
            auto_gain: true,
            rise_since: None,
            rect: None,
            state: State::Free,
            held: Vec::new(),
            held_start: 0.0,
            rate,
        }
    }

    /// Samples in a sweep.
    fn span_frames(&self) -> usize {
        ((self.span / 1000.0 * self.rate).round() as usize).max(2)
    }

    /// The samples it needs of the newest: a sweep, and before it a sweep
    /// or 50 ms, whichever is longer, to find a trigger in (a period of
    /// anything down to 20 Hz, however short the sweep).
    pub fn frames_needed(&self) -> usize {
        let n = self.span_frames();
        n + n.max((self.rate * 0.05) as usize)
    }

    /// A longer sweep (`longer`) or a shorter one.
    pub fn sweep(&mut self, longer: bool) {
        let i = SPANS.iter().position(|&s| s == self.span).unwrap_or(4);
        let j = if longer { (i + 1).min(SPANS.len() - 1) } else { i.saturating_sub(1) };
        self.span = SPANS[j];
        // A held sweep was another length.
        self.held.clear();
    }

    /// The next trigger mode: auto, normal, off, round.
    pub fn next_trigger(&mut self) {
        self.trigger = self.trigger.next();
        self.held.clear();
    }

    /// The next gain, round: auto, then ×1, ×2, ×5 ... ×1000, then auto.
    pub fn next_gain(&mut self) {
        if self.auto_gain {
            self.auto_gain = false;
            self.gain = GAINS[0];
        } else {
            match GAINS.iter().position(|&g| g == self.gain) {
                Some(i) if i + 1 < GAINS.len() => self.gain = GAINS[i + 1],
                _ => {
                    self.auto_gain = true;
                    self.rise_since = None;
                }
            }
        }
    }

    /// In auto, the gain for a sweep whose largest sample is `peak`, `now`:
    /// the largest step that keeps it inside the headroom, at once if lower,
    /// after [`RISE_AFTER`] if higher.
    fn settle_gain(&mut self, peak: f32, now: Instant) {
        if !self.auto_gain {
            return;
        }
        let fits = GAINS.iter().rev().copied().find(|g| peak * g <= HEADROOM).unwrap_or(GAINS[0]);
        if fits < self.gain {
            self.gain = fits;
            self.rise_since = None;
        } else if fits > self.gain {
            let since = *self.rise_since.get_or_insert(now);
            if now.duration_since(since) >= RISE_AFTER {
                self.gain = fits;
                self.rise_since = None;
            }
        } else {
            self.rise_since = None;
        }
    }

    /// Draw `samples` (mono, newest last) in `r`; `pointer`
    /// reads out where it is.
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        font: Option<&Font>,
        fs: f32,
        r: Rect,
        samples: &[f32],
        pointer: Option<Pt>,
    ) {
        self.rect = Some(r);
        let mut bg = Path::new();
        bg.rounded_rect(r.inset(-1.0), 4.0);
        c.fill(&bg, ink::plot());

        // The sweep: from a trigger, else (normal) the one held, else the newest.
        let n = self.span_frames();
        let found = match self.trigger {
            Trigger::Off => None,
            Trigger::Auto | Trigger::Normal => {
                let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
                trigger::rising_edge(samples, n, (peak * 0.1).max(1e-4))
            }
        };
        let mut held = std::mem::take(&mut self.held);
        let (samples, start) = match found {
            Some(t) => {
                if self.trigger == Trigger::Normal {
                    let i = t.floor() as usize;
                    held.clear();
                    held.extend(&samples[i..]);
                    self.held_start = t - i as f32;
                }
                self.state = State::Triggered;
                (samples, t)
            }
            None if self.trigger == Trigger::Normal => {
                self.state = State::Waiting;
                (&held[..], self.held_start)
            }
            None => {
                self.state = State::Free;
                (samples, samples.len().saturating_sub(n) as f32)
            }
        };

        // The sweep's own largest sample sets the auto gain.
        let shown = &samples[(start as usize).min(samples.len())..(start as usize + n + 1).min(samples.len())];
        let peak = shown.iter().fold(0f32, |m, s| m.max(s.abs()));
        self.settle_gain(peak, Instant::now());

        self.grid(c, font, fs, r);
        let y_of = |v: f32| r.y + r.h / 2.0 - v * self.gain * r.h / 2.0;
        let clampy = |y: f32| y.clamp(r.y - 2.0, r.bottom() + 2.0);
        c.clip(Some(r));
        let per_px = n as f32 / r.w.max(1.0);
        let at = |t: f32| {
            // A sample between two, by straight line.
            let i = t.floor().max(0.0) as usize;
            let (a, b) = (samples.get(i).copied().unwrap_or(0.0), samples.get(i + 1).copied().unwrap_or(0.0));
            a + (b - a) * t.fract()
        };
        if samples.is_empty() {
            // Nothing yet.
        } else if per_px <= 2.0 {
            // A line through the samples, from the trigger's fraction on.
            let mut p = Path::new();
            let first = start.ceil() as usize;
            let mut pts = vec![Pt::new(r.x, clampy(y_of(at(start))))];
            for (i, &v) in samples.iter().enumerate().skip(first).take(n + 2) {
                let x = r.x + (i as f32 - start) / n as f32 * r.w;
                pts.push(Pt::new(x, clampy(y_of(v))));
            }
            p.polyline(pts);
            c.stroke(&p, &Stroke::new(1.6), ink::trace());
        } else {
            // A band: each column's least and most, at least a pixel tall.
            let cols = r.w.ceil() as usize;
            let mut top = Vec::with_capacity(cols);
            let mut bottom = Vec::with_capacity(cols);
            for col in 0..cols {
                // Past the samples there are (a sweep longer than what has
                // come so far): the last one's.
                let a = ((start + col as f32 * per_px) as usize).min(samples.len() - 1);
                let b = ((start + (col + 1) as f32 * per_px).ceil() as usize).clamp(a + 1, samples.len());
                let (lo, hi) = samples[a..b]
                    .iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &s| (lo.min(s), hi.max(s)));
                let (y0, y1) = (clampy(y_of(hi)), clampy(y_of(lo)));
                let mid = (y0 + y1) / 2.0;
                let (y0, y1) = (y0.min(mid - 0.6), y1.max(mid + 0.6));
                let x = r.x + col as f32;
                top.push(Pt::new(x, y0));
                bottom.push(Pt::new(x + 1.0, y1));
            }
            let mut p = Path::new();
            if let Some(f) = top.first() {
                p.move_to(f.x, f.y);
                for t in &top {
                    p.line_to(t.x, t.y).line_to(t.x + 1.0, t.y);
                }
                for b in bottom.iter().rev() {
                    p.line_to(b.x, b.y).line_to(b.x - 1.0, b.y);
                }
                p.close();
            }
            c.fill(&p, ink::trace());
        }

        if let (Some(p), Some(f)) = (pointer.filter(|p| r.contains(*p)), font) {
            c.line(Pt::new(p.x, r.y), Pt::new(p.x, r.bottom()), 1.0, ink::text().alpha(0.35));
            let t = (p.x - r.x) / r.w * self.span;
            let v = at(start + (p.x - r.x) / r.w * n as f32);
            let text = format!("{}  {v:+.3}", ms_text(t, true));
            tag(c, f, &text, fs, Pt::new(p.x, r.bottom() - fs * 0.6), r);
        }
        c.clip(None);

        if let Some(f) = font {
            let mode = match (self.trigger, self.state) {
                (Trigger::Off, _) => "trigger off".to_string(),
                (t, State::Triggered) => format!("{}: triggered", t.name()),
                (t, State::Free) => format!("{}: free-running", t.name()),
                (t, State::Waiting) => format!("{}: waiting", t.name()),
            };
            let gain = match (self.auto_gain, self.gain == 1.0) {
                (true, _) => format!("  ·  auto ×{}", self.gain),
                (false, true) => String::new(),
                (false, false) => format!("  ·  ×{}", self.gain),
            };
            let label = format!("time  ·  {}{gain}  ·  {mode}", ms_text(self.span, false));
            c.text(f, &label, fs * 0.8, Pt::new(r.x + fs * 0.5, r.y + fs * 1.2), Align::Left, ink::label().alpha(0.8));
        }
        self.held = held;
    }

    fn grid(&self, c: &mut Canvas, font: Option<&Font>, fs: f32, r: Rect) {
        // Level: full scale (over the gain), halves and zero.
        for k in [-2.0f32, -1.0, 0.0, 1.0, 2.0] {
            let y = r.y + r.h / 2.0 - k / 2.0 * r.h / 2.0;
            let ink = if k == 0.0 { ink::grid() } else { ink::grid_minor() };
            c.line(Pt::new(r.x, y), Pt::new(r.right(), y), 1.0, ink);
            if let Some(f) = font.filter(|_| k.abs() != 1.0 || r.h > fs * 6.0) {
                let v = k / 2.0 / self.gain;
                let text = if v == 0.0 { "0".to_string() } else { format!("{v:+}") };
                let at = Pt::new(r.x - fs * 0.5, y + f.cap_height(fs * 0.85) / 2.0);
                c.text(f, &text, fs * 0.85, at, Align::Right, ink::label());
            }
        }
        // Time: round steps from the start of the sweep.
        let step = nice_step(self.span / (r.w / (fs * 6.0)).max(1.0));
        let mut t = 0.0;
        while t <= self.span + 1e-4 {
            let x = r.x + t / self.span * r.w;
            c.line(Pt::new(x, r.y), Pt::new(x, r.bottom()), 1.0, ink::grid());
            if let Some(f) = font {
                let text = ms_text(t, false);
                let tw = f.width(&text, fs * 0.85);
                if x + tw / 2.0 < c.width as f32 && x - tw / 2.0 > 0.0 {
                    c.text(f, &text, fs * 0.85, Pt::new(x, r.bottom() + fs * 1.3), Align::Center, ink::label());
                }
            }
            t += step;
        }
    }
}

/// A time for people: "20 ms", "0.5 ms", "1.25 s"; `precise` keeps
/// decimals that axis labels would drop.
fn ms_text(ms: f32, precise: bool) -> String {
    if ms >= 1000.0 {
        format!("{} s", trim(ms / 1000.0, if precise { 3 } else { 2 }))
    } else {
        format!("{} ms", trim(ms, if precise { 2 } else { 1 }))
    }
}

/// `v` to at most `places` decimals, without trailing zeros.
fn trim(v: f32, places: usize) -> String {
    let s = format!("{v:.places$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read() {
        assert_eq!(ms_text(20.0, false), "20 ms");
        assert_eq!(ms_text(0.5, false), "0.5 ms");
        assert_eq!(ms_text(1500.0, false), "1.5 s");
        assert_eq!(ms_text(3.333, true), "3.33 ms");
    }

    #[test]
    fn draws_every_sweep() {
        let rate = 48000.0;
        let wave: Vec<f32> =
            (0..48000).map(|i| 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / rate).sin()).collect();
        let r = Rect::new(4.0, 4.0, 300.0, 100.0);
        let mut s = Scope::new(rate);
        s.span = 1.0;
        for _ in 0..SPANS.len() {
            let mut c = Canvas::new(308, 108);
            let need = s.frames_needed();
            s.draw(&mut c, None, 12.0, r, &wave[wave.len() - need..], Some(Pt::new(50.0, 50.0)));
            assert_eq!(s.state, State::Triggered, "{} ms", s.span);
            // The trace reaches half way up (amplitude 0.5) and no further;
            // half way down too once the sweep is over half a period.
            let lit = |y: u32| (4..304).any(|x| c.rgb_at(x, y) == 0x4fc3f7);
            assert!(lit(30) && !lit(20) && !lit(88), "{} ms", s.span);
            assert!(lit(77) || s.span < 2.0, "{} ms", s.span);
            s.sweep(true);
        }
        // Nothing yet, or silence: no trigger, no panic.
        let mut c = Canvas::new(308, 108);
        s.draw(&mut c, None, 12.0, r, &[], None);
        s.draw(&mut c, None, 12.0, r, &[0.0; 4800], None);
        assert_eq!(s.state, State::Free);
    }

    #[test]
    fn trigger_modes() {
        let rate = 48000.0;
        let wave: Vec<f32> = (0..4800).map(|i| 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / rate).sin()).collect();
        let silence = [0.0f32; 4800];
        let r = Rect::new(4.0, 4.0, 300.0, 100.0);
        let lit = |c: &Canvas, y: u32| (4..304).any(|x| c.rgb_at(x, y) == 0x4fc3f7);
        let mut s = Scope::new(rate);
        // Off: never triggered, even by a wave that would trigger.
        s.trigger = Trigger::Off;
        s.draw(&mut Canvas::new(308, 108), None, 12.0, r, &wave, None);
        assert_eq!(s.state, State::Free);
        // Normal: a wave triggers; silence after it keeps that sweep up.
        s.next_trigger();
        assert_eq!(s.trigger, Trigger::Auto);
        s.next_trigger();
        assert_eq!(s.trigger, Trigger::Normal);
        s.draw(&mut Canvas::new(308, 108), None, 12.0, r, &wave, None);
        assert_eq!(s.state, State::Triggered);
        let mut c = Canvas::new(308, 108);
        s.draw(&mut c, None, 12.0, r, &silence, None);
        assert_eq!(s.state, State::Waiting);
        assert!(lit(&c, 30) && lit(&c, 77), "the wave held");
        // Auto: silence shows silence, flat at zero.
        s.trigger = Trigger::Auto;
        let mut c = Canvas::new(308, 108);
        s.draw(&mut c, None, 12.0, r, &silence, None);
        assert_eq!(s.state, State::Free);
        // A flat line at zero, a band 1.2 px tall over rows 53 and 54.
        let faint = (4..304).any(|x| c.rgb_at(x, 54) & 0xff > 0x80);
        assert!(!lit(&c, 30) && faint, "flat");
        assert_eq!(Trigger::parse("normal"), Some(Trigger::Normal));
        assert_eq!(Trigger::parse("sometimes"), None);
    }

    #[test]
    fn sweeps_and_gains_step() {
        let mut s = Scope::new(48000.0);
        assert_eq!(s.frames_needed(), 960 + 2400);
        s.sweep(true);
        assert_eq!(s.span, 50.0);
        for _ in 0..20 {
            s.sweep(true);
        }
        assert_eq!(s.span, 500.0);
        // Auto, then ×1 up to ×1000, then auto again.
        assert!(s.auto_gain);
        s.next_gain();
        assert_eq!((s.auto_gain, s.gain), (false, 1.0));
        s.next_gain();
        assert_eq!(s.gain, 2.0);
        for _ in 0..8 {
            s.next_gain();
        }
        assert_eq!((s.auto_gain, s.gain), (false, 1000.0));
        s.next_gain();
        assert!(s.auto_gain);
    }

    #[test]
    fn auto_gain_falls_at_once_and_rises_late() {
        let mut s = Scope::new(48000.0);
        let t = Instant::now();
        let later = |ms: u64| t + Duration::from_millis(ms);
        // Small: up only after a second of being small.
        s.settle_gain(0.04, t);
        assert_eq!(s.gain, 1.0);
        s.settle_gain(0.04, later(500));
        assert_eq!(s.gain, 1.0);
        s.settle_gain(0.04, later(1000));
        assert_eq!(s.gain, 20.0, "0.04 × 20 = 0.8, inside 0.9; × 50 would clip");
        // Loud: down at once.
        s.settle_gain(0.3, later(1100));
        assert_eq!(s.gain, 2.0);
        // A dip shorter than a second doesn't raise it.
        s.settle_gain(0.01, later(1200));
        s.settle_gain(0.3, later(1700));
        s.settle_gain(0.01, later(1800));
        s.settle_gain(0.01, later(2500));
        assert_eq!(s.gain, 2.0, "the dip restarted the wait");
        s.settle_gain(0.01, later(2800));
        assert_eq!(s.gain, 50.0);
        // Silence: as high as it goes. Over full scale: ×1.
        s.settle_gain(0.0, later(2800));
        s.settle_gain(0.0, later(3800));
        assert_eq!(s.gain, 1000.0);
        s.settle_gain(1.5, later(3900));
        assert_eq!(s.gain, 1.0);
        // Fixed: left alone.
        s.auto_gain = false;
        s.gain = 5.0;
        s.settle_gain(0.001, later(9000));
        assert_eq!(s.gain, 5.0);
    }
}
