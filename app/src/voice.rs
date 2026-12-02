//! A singer followed: each 10 ms pitch kept as a trail, steadied a little
//! (a median of five); the trail cut into notes (a semitone held 100 ms);
//! and how well they are pitched, in cents from the reference. Drawn three
//! ways: a tuner, the trail on a semitone grid, and the score.

use std::collections::VecDeque;

use specan_dsp::note::{self, Note, Reference};
use specan_dsp::pitch::Pitch;
use view2dplus_vector::{Align, Canvas, Color, Font, Path, Pt, Rect, Stroke};

use crate::view::ink;
use crate::waterfall;

/// Seconds of trail kept, and shown.
const KEEP: f64 = 12.0;
pub const SHOWN: f64 = 8.0;
/// Pitches the median steadies over.
const MEDIAN: usize = 5;
/// A semitone held this long is a note.
const HOLD: f64 = 0.1;
/// Unvoiced this long ends a note.
const QUIET: f64 = 0.05;
/// Recent, for the score: the last this many seconds.
const RECENT: f64 = 10.0;
/// In tune: within these many cents.
pub const GOOD: f32 = 10.0;
pub const FAIR: f32 = 25.0;

/// A point of the trail: when (seconds of sound), the steadied pitch if
/// voiced, and its error in cents if it was part of a note.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub t: f64,
    pub hz: Option<f32>,
    pub cents: Option<f32>,
}

/// A note sung: which, from when to when, and its error in cents: the mean
/// and the spread (standard deviation, vibrato included).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sung {
    pub midi: i32,
    pub start: f64,
    pub end: f64,
    pub mean: f32,
    pub spread: f32,
}

/// A note being sung, or that may be.
#[derive(Debug, Clone, Default)]
struct Growing {
    midi: i32,
    start: f64,
    end: f64,
    cents: Vec<f32>,
}

impl Growing {
    fn sung(&self) -> Sung {
        let n = self.cents.len().max(1) as f32;
        let mean = self.cents.iter().sum::<f32>() / n;
        let var = self.cents.iter().map(|c| (c - mean) * (c - mean)).sum::<f32>() / n;
        Sung { midi: self.midi, start: self.start, end: self.end, mean, spread: var.sqrt() }
    }
}

/// Time in notes, and how much of it within [`GOOD`] and [`FAIR`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tally {
    pub points: u32,
    pub good: u32,
    pub fair: u32,
}

impl Tally {
    fn add(&mut self, cents: f32) {
        self.points += 1;
        self.good += (cents.abs() <= GOOD) as u32;
        self.fair += (cents.abs() <= FAIR) as u32;
    }

    /// Percentages within good and fair, if anything was sung.
    pub fn percent(&self) -> Option<(f32, f32)> {
        (self.points > 0).then(|| {
            let n = self.points as f32 / 100.0;
            (self.good as f32 / n, self.fair as f32 / n)
        })
    }
}

#[derive(Debug)]
pub struct Voice {
    /// A4's frequency, Hz.
    pub a4: f32,
    pub reference: Reference,
    trail: VecDeque<Point>,
    /// The newest window's pitch, as detected.
    pub latest: Option<Pitch>,
    recent: VecDeque<f32>,
    current: Option<Growing>,
    candidate: Option<Growing>,
    quiet_since: Option<f64>,
    /// Notes sung, oldest first (the last 64).
    pub notes: VecDeque<Sung>,
    pub session: Tally,
    /// The trail's semitone range shown, kept until the singing leaves it.
    range: Option<(f32, f32)>,
}

impl Voice {
    pub fn new(a4: f32) -> Voice {
        Voice {
            a4,
            reference: Reference::Semitone,
            trail: VecDeque::new(),
            latest: None,
            recent: VecDeque::new(),
            current: None,
            candidate: None,
            quiet_since: None,
            notes: VecDeque::new(),
            session: Tally::default(),
            range: None,
        }
    }

    /// Forget the trail, the notes and the score.
    pub fn reset(&mut self) {
        *self = Voice::new(self.a4);
    }

    /// The pitch `p` of the window whose middle is `t` seconds into the sound.
    pub fn push(&mut self, p: Pitch, t: f64) {
        self.latest = Some(p);
        let mut point = Point { t, hz: None, cents: None };
        if p.voiced() {
            self.quiet_since = None;
            if self.recent.len() == MEDIAN {
                self.recent.pop_front();
            }
            self.recent.push_back(p.hz);
            let mut sorted: Vec<f32> = self.recent.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let hz = sorted[sorted.len() / 2];
            let n = self.reference.target(hz, self.a4);
            point.hz = Some(hz);
            point.cents = self.note_on(n, t);
        } else {
            let since = *self.quiet_since.get_or_insert(t);
            self.recent.clear();
            if t - since >= QUIET {
                self.finish();
                self.candidate = None;
            }
        }
        self.trail.push_back(point);
        while self.trail.front().is_some_and(|f| f.t < t - KEEP) {
            self.trail.pop_front();
        }
    }

    /// A voiced point on note `n`: part of the note being sung, or of one
    /// that may be starting. Its error, if in a note.
    fn note_on(&mut self, n: Note, t: f64) -> Option<f32> {
        if let Some(c) = self.current.as_mut().filter(|c| c.midi == n.midi) {
            c.cents.push(n.cents);
            c.end = t;
            self.candidate = None;
            self.session.add(n.cents);
            return Some(n.cents);
        }
        let c = match self.candidate.as_mut().filter(|c| c.midi == n.midi) {
            Some(c) => c,
            None => self.candidate.insert(Growing { midi: n.midi, start: t, end: t, cents: Vec::new() }),
        };
        c.cents.push(n.cents);
        c.end = t;
        if c.end - c.start < HOLD - 1e-6 {
            return None;
        }
        // Held long enough: a note, from when it began.
        let c = self.candidate.take().expect("there is one");
        self.finish();
        for &cents in &c.cents {
            self.session.add(cents);
        }
        for p in self.trail.iter_mut().filter(|p| p.t >= c.start && p.hz.is_some()) {
            p.cents = Some(self.reference.target(p.hz.expect("voiced"), self.a4).cents);
        }
        self.current = Some(c);
        Some(n.cents)
    }

    fn finish(&mut self) {
        if let Some(c) = self.current.take() {
            if self.notes.len() == 64 {
                self.notes.pop_front();
            }
            self.notes.push_back(c.sung());
        }
    }

    /// The pitch now, steadied, if voiced, as a note.
    pub fn now(&self) -> Option<(f32, Note)> {
        let p = self.trail.back().filter(|_| self.latest.is_some_and(|l| l.voiced()))?;
        let hz = p.hz?;
        Some((hz, self.reference.target(hz, self.a4)))
    }

    /// The note being sung, so far.
    pub fn singing(&self) -> Option<Sung> {
        self.current.as_ref().map(Growing::sung)
    }

    /// The last note: the one being sung, else the last finished.
    pub fn last_note(&self) -> Option<Sung> {
        self.singing().or_else(|| self.notes.back().copied())
    }

    /// The score over the last [`RECENT`] seconds.
    pub fn recent(&self) -> Tally {
        let mut t = Tally::default();
        let newest = self.trail.back().map_or(0.0, |p| p.t);
        for c in self.trail.iter().filter(|p| p.t >= newest - RECENT).filter_map(|p| p.cents) {
            t.add(c);
        }
        t
    }

    /// The pitch now in one line: "A3 +4¢ · 220.5 Hz · clarity 0.94 · in tune 78%".
    pub fn readout(&self) -> String {
        let score = self.session.percent().map_or(String::new(), |(g, _)| format!("  ·  in tune {g:.0}%"));
        match (self.now(), self.latest) {
            (Some((hz, n)), Some(p)) => {
                format!("voice {} {:+.0}¢  ·  {hz:.1} Hz  ·  clarity {:.2}{score}", n.name(), n.cents, p.clarity)
            }
            _ => format!("voice —{score}"),
        }
    }

    /// The tuner in `r`: the note in large, its error and frequency, and a
    /// bar of cents with a needle. Unvoiced, the last note, dimmed.
    pub fn draw_tuner(&self, c: &mut Canvas, f: &Font, fs: f32, r: Rect) {
        panel(c, r);
        let now = self.now();
        let shown = now.map(|(_, n)| n).or_else(|| self.last_note().map(|s| Note { midi: s.midi, cents: s.mean }));
        let mid = r.x + r.w / 2.0;
        let bar_y = r.bottom() - fs * 2.6;
        let big = (r.h * 0.42).min(r.w * 0.28).min(fs * 7.0).max(fs);
        let name_y = (r.y + fs * 0.8 + f.cap_height(big)).min(bar_y - fs * 2.6);
        match shown {
            Some(n) => {
                let colour = if now.is_some() { accuracy(n.cents) } else { ink::label().alpha(0.5) };
                c.text(f, &n.name(), big, Pt::new(mid, name_y), Align::Center, colour);
                let detail = match now {
                    Some((hz, _)) => format!("{:+.0}¢   ·   {hz:.1} Hz", n.cents),
                    None => "last note".to_string(),
                };
                c.text(f, &detail, fs * 1.2, Pt::new(mid, name_y + fs * 1.9), Align::Center, ink::text());
            }
            None => {
                let msg = "sing (or play) a note";
                c.text(f, msg, fs * 1.2, Pt::new(mid, r.y + r.h * 0.4), Align::Center, ink::label());
            }
        }
        // The bar: -50 to +50 cents, fair and good shaded, ticks labelled.
        let (x0, x1) = (r.x + fs * 1.5, r.right() - fs * 1.5);
        let x_of = |cents: f32| x0 + (cents.clamp(-50.0, 50.0) + 50.0) / 100.0 * (x1 - x0);
        let h = fs * 0.55;
        let mut bar = Path::new();
        bar.rounded_rect(Rect::new(x0, bar_y - h / 2.0, x1 - x0, h), h / 2.0);
        c.fill(&bar, ink::grid());
        for (lim, colour) in [(FAIR, ink::held().alpha(0.3)), (GOOD, good().alpha(0.5))] {
            c.fill_rect(Rect::new(x_of(-lim), bar_y - h / 2.0, x_of(lim) - x_of(-lim), h), colour);
        }
        for cents in [-50.0f32, -25.0, -10.0, 0.0, 10.0, 25.0, 50.0] {
            let x = x_of(cents);
            c.line(Pt::new(x, bar_y + h / 2.0), Pt::new(x, bar_y + h / 2.0 + fs * 0.3), 1.0, ink::label());
            if cents.abs() != 10.0 || (x1 - x0) > fs * 20.0 {
                let text = if cents == 0.0 { "0".to_string() } else { format!("{cents:+.0}") };
                c.text(f, &text, fs * 0.8, Pt::new(x, bar_y + h / 2.0 + fs * 1.3), Align::Center, ink::label());
            }
        }
        if let Some((_, n)) = now {
            let x = x_of(n.cents);
            let colour = accuracy(n.cents);
            c.line(Pt::new(x, bar_y - fs * 1.1), Pt::new(x, bar_y + h / 2.0), 2.5, colour);
            let mut d = Path::new();
            d.move_to(x, bar_y - fs * 0.6)
                .line_to(x + fs * 0.45, bar_y - fs * 1.3)
                .line_to(x - fs * 0.45, bar_y - fs * 1.3);
            c.fill(d.close(), colour);
        }
    }

    /// The score in `r`: in tune (within ±10¢) as a large percentage, within
    /// ±25¢, the last 10 s, notes, and the last note's error.
    pub fn draw_score(&self, c: &mut Canvas, f: &Font, fs: f32, r: Rect) {
        panel(c, r);
        let x = r.x + fs * 1.2;
        let mut y = r.y + fs * 1.6;
        c.text(f, "in tune", fs * 0.9, Pt::new(x, y), Align::Left, ink::label());
        let big = (r.h * 0.22).min(fs * 3.2).max(fs);
        y += big + fs * 0.4;
        let (pct, colour) = match self.session.percent() {
            Some((g, _)) => (
                format!("{g:.0}%"),
                if g >= 70.0 {
                    good()
                } else if g >= 40.0 {
                    ink::held()
                } else {
                    ink::accent()
                },
            ),
            None => ("—".into(), ink::label()),
        };
        c.text(f, &pct, big, Pt::new(x, y), Align::Left, colour);
        let tail = format!("of sung time within ±{GOOD:.0}¢");
        c.text(f, &tail, fs * 0.85, Pt::new(x + f.width(&pct, big) + fs * 0.6, y), Align::Left, ink::label());
        let line = fs * 1.55;
        y += line * 1.2;
        let pc = |t: Tally, i: usize| {
            t.percent().map_or("—".into(), |p| format!("{:.0}%", if i == 0 { p.0 } else { p.1 }))
        };
        let recent = self.recent();
        let rows = [
            (format!("within ±{FAIR:.0}¢"), pc(self.session, 1)),
            (format!("last {RECENT:.0} s"), format!("{} · {}", pc(recent, 0), pc(recent, 1))),
            ("notes".to_string(), self.notes.len().to_string() + if self.current.is_some() { " + 1" } else { "" }),
            (
                "last note".to_string(),
                self.last_note()
                    .map_or("—".into(), |s| format!("{}  {:+.0}¢  ±{:.0}", note::name(s.midi), s.mean, s.spread)),
            ),
        ];
        let col = x + fs * 6.5;
        for (k, v) in rows {
            if y > r.bottom() - fs * 0.5 {
                break;
            }
            c.text(f, &k, fs * 0.9, Pt::new(x, y), Align::Left, ink::label());
            c.text(f, &v, fs * 0.95, Pt::new(col, y), Align::Left, ink::text());
            y += line;
        }
    }

    /// The sung line between times `span`, each point placed by `at` (time,
    /// Hz), `width` wide: a run per colour (green, amber, red by the error;
    /// grey between notes), or all in `only`. Broken where nothing was sung.
    fn sung_line(
        &self,
        c: &mut Canvas,
        span: (f64, f64),
        at: impl Fn(f64, f32) -> Pt,
        width: f32,
        only: Option<Color>,
    ) {
        let class = |p: &Point| {
            p.cents.map_or(3, |c| match c.abs() {
                c if c <= GOOD => 0,
                c if c <= FAIR => 1,
                _ => 2,
            })
        };
        let colours = match only {
            Some(c) => [c; 4],
            None => [good(), ink::held(), ink::accent(), ink::label().alpha(0.6)],
        };
        let mut run: Vec<Pt> = Vec::new();
        let mut run_class = 3;
        let mut last_t = f64::NEG_INFINITY;
        let flush = |c: &mut Canvas, run: &mut Vec<Pt>, k: usize| {
            if run.len() >= 2 {
                let mut p = Path::new();
                p.polyline(run.iter().copied());
                c.stroke(&p, &Stroke::new(width), colours[k]);
            } else if let Some(&q) = run.first() {
                let mut p = Path::new();
                p.circle(q.x, q.y, width * 0.55);
                c.fill(&p, colours[k]);
            }
            run.clear();
        };
        for p in self.trail.iter().filter(|p| p.t >= span.0 && p.t <= span.1) {
            let Some(hz) = p.hz else {
                flush(c, &mut run, run_class);
                continue;
            };
            let q = at(p.t, hz);
            let k = class(p);
            if p.t - last_t > 0.03 {
                flush(c, &mut run, run_class);
            } else if k != run_class {
                // The runs meet: the new one starts where the old one ended.
                let joint = run.last().copied();
                flush(c, &mut run, run_class);
                run.extend(joint);
            }
            run.push(q);
            run_class = k;
            last_t = p.t;
        }
        flush(c, &mut run, run_class);
    }

    /// The pitch over the waterfall in `r`: at its frequency on `axis`, at
    /// the row of its time (`newest`, the top row's, seconds of sound; a row
    /// each `row_seconds` down), coloured by its error over a dark edge so
    /// it shows on any colour; each note's ideal frequency a faint line
    /// beside it.
    pub fn draw_on_waterfall(&self, c: &mut Canvas, r: Rect, axis: &waterfall::Axis, newest: f64, row_seconds: f32) {
        let y0 = r.y.ceil();
        let y_of = |t: f64| y0 + ((newest - t) / row_seconds as f64) as f32 + 0.5;
        let oldest = newest - (r.h / row_seconds.recip()) as f64;
        let span = (oldest, newest + row_seconds as f64 / 2.0);
        c.clip(Some(r));
        let notes = self.notes.iter().copied().chain(self.singing());
        for s in notes.filter(|s| s.end >= span.0 && s.start <= span.1) {
            let x = axis.px(note::hz_of(s.midi as f32, self.a4));
            let (top, bottom) = (y_of(s.end.min(span.1)), y_of(s.start.max(span.0)));
            c.line(Pt::new(x, top), Pt::new(x, bottom), 1.0, ink::text().alpha(0.45));
        }
        let at = |t: f64, hz: f32| Pt::new(axis.px(hz), y_of(t));
        self.sung_line(c, span, at, 3.6, Some(ink::background().alpha(0.7)));
        self.sung_line(c, span, at, 1.8, None);
        c.clip(None);
    }

    /// The notes as upright lines over the waterfall in `r` on `axis`: each
    /// semitone faint, each C (an octave) stronger; named under `r` as room
    /// allows: every note, the white keys, or the Cs. Piano range, A0 to C8.
    pub fn draw_note_lines(&self, c: &mut Canvas, font: Option<&Font>, fs: f32, r: Rect, axis: &waterfall::Axis) {
        let x_of = |m: i32| axis.px(note::hz_of(m as f32, self.a4));
        let (lo, hi) = (axis.hz(r.x), axis.hz(r.right()));
        let m0 = (note::midi_of(lo.max(1.0), self.a4).ceil() as i32).max(21);
        let m1 = (note::midi_of(hi, self.a4).floor() as i32).min(108);
        if m0 > m1 {
            return;
        }
        // Pixels a semitone, where they are narrowest (low, on a linear axis).
        let semi = (x_of(m0 + 1) - x_of(m0)).abs();
        let white = |m: i32| !matches!(m.rem_euclid(12), 1 | 3 | 6 | 8 | 10);
        c.clip(Some(r));
        for m in m0..=m1 {
            let octave = m.rem_euclid(12) == 0;
            if !octave && semi < 3.0 {
                continue;
            }
            let ink =
                if octave { ink::text().alpha(0.3) } else { ink::text().alpha(if white(m) { 0.13 } else { 0.07 }) };
            let x = x_of(m);
            c.line(Pt::new(x, r.y), Pt::new(x, r.bottom()), 1.0, ink);
        }
        c.clip(None);
        let Some(f) = font else { return };
        let size = fs * 0.75;
        let need = |text: &str| f.width(text, size) + fs * 0.4;
        let named: Box<dyn Fn(i32) -> bool> = if semi >= need("C#4") {
            Box::new(|_| true)
        } else if semi >= need("C4") {
            Box::new(white)
        } else if semi * 12.0 >= need("C4") {
            Box::new(|m: i32| m.rem_euclid(12) == 0)
        } else {
            return;
        };
        let y = r.bottom() + f.cap_height(size) + fs * 0.35;
        for m in (m0..=m1).filter(|&m| named(m)) {
            let octave = m.rem_euclid(12) == 0;
            let colour = if octave { ink::text() } else { ink::label() };
            c.text(f, &note::name(m), size, Pt::new(x_of(m), y), Align::Center, colour);
        }
    }

    /// The trail in `r`: pitch on a semitone grid, named, over the last
    /// [`SHOWN`] seconds; each note's ideal pitch faint behind; the sung line
    /// coloured by how far off it is (grey between notes), broken where
    /// nothing was sung.
    pub fn draw_trail(&mut self, c: &mut Canvas, font: Option<&Font>, fs: f32, r: Rect) {
        panel(c, r);
        let newest = self.trail.back().map_or(0.0, |p| p.t);
        let from = newest - SHOWN;
        let midi = |hz: f32| note::midi_of(hz, self.a4);
        // The range: kept while the singing stays inside, else centred on it.
        let seen = self.trail.iter().filter(|p| p.t >= from).filter_map(|p| p.hz).map(midi);
        let (lo, hi) = seen.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), m| (a.min(m), b.max(m)));
        let fits = |r: (f32, f32)| lo >= r.0 + 0.5 && hi <= r.1 - 0.5;
        if lo.is_finite() && !self.range.is_some_and(fits) {
            let half = ((hi - lo) / 2.0 + 1.5).max(6.0);
            let mid = (lo + hi) / 2.0;
            self.range = Some((mid - half, mid + half));
        }
        let (m0, m1) = self.range.unwrap_or((57.0, 69.0));
        let y_of = |m: f32| r.bottom() - (m - m0) / (m1 - m0) * r.h;
        let x_of = |t: f64| r.x + ((t - from) / SHOWN) as f32 * r.w;
        // Semitones: lines, C stronger; named where there is room (all, or
        // the white keys), a line apart at least.
        let room = r.h / (m1 - m0);
        let mut last_label = f32::INFINITY;
        for m in m0.ceil() as i32..=m1.floor() as i32 {
            let y = y_of(m as f32);
            let c_note = m.rem_euclid(12) == 0;
            c.line(Pt::new(r.x, y), Pt::new(r.right(), y), 1.0, if c_note { ink::grid() } else { ink::grid_minor() });
            let natural = !matches!(m.rem_euclid(12), 1 | 3 | 6 | 8 | 10);
            let fits = last_label - y >= fs * 0.95 && y > r.y + fs * 0.4;
            if let Some(f) = font.filter(|_| fits && (natural || room >= fs * 0.95)) {
                last_label = y;
                let at = Pt::new(r.x - fs * 0.5, y + f.cap_height(fs * 0.8) / 2.0);
                c.text(f, &note::name(m), fs * 0.8, at, Align::Right, ink::label());
            }
        }
        if let Some(f) = font {
            for s in 1..SHOWN as i32 {
                let x = x_of(newest - s as f64);
                c.line(Pt::new(x, r.y), Pt::new(x, r.bottom()), 1.0, ink::grid_minor());
                if s % 2 == 0 {
                    let at = Pt::new(x, r.bottom() - fs * 0.4);
                    c.text(f, &format!("−{s} s"), fs * 0.75, at, Align::Center, ink::label().alpha(0.7));
                }
            }
        }
        c.clip(Some(r));
        // The notes' ideal pitches.
        let notes = self.notes.iter().copied().chain(self.singing());
        for s in notes.filter(|s| s.end >= from) {
            let y = y_of(s.midi as f32);
            let band = Rect::new(x_of(s.start), y - 2.5, (x_of(s.end) - x_of(s.start)).max(2.0), 5.0);
            let mut p = Path::new();
            p.rounded_rect(band, 2.5);
            c.fill(&p, ink::text().alpha(0.13));
        }
        self.sung_line(c, (from - 0.02, f64::INFINITY), |t, hz| Pt::new(x_of(t), y_of(midi(hz))), 2.2, None);
        c.clip(None);
        if let Some(f) = font {
            let label = format!("pitch  ·  A4 = {:.0} Hz  ·  nearest semitone", self.a4);
            c.text(f, &label, fs * 0.8, Pt::new(r.x + fs * 0.5, r.y + fs * 1.2), Align::Left, ink::label().alpha(0.8));
        }
    }
}

/// A panel's background.
fn panel(c: &mut Canvas, r: Rect) {
    let mut bg = Path::new();
    bg.rounded_rect(r.inset(-1.0), 4.0);
    c.fill(&bg, ink::plot());
}

pub fn good() -> Color {
    Color::rgb(0x66d17a)
}

/// Green within ±10¢, amber within ±25¢, red beyond.
pub fn accuracy(cents: f32) -> Color {
    match cents.abs() {
        c if c <= GOOD => good(),
        c if c <= FAIR => ink::held(),
        _ => ink::accent(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use specan_dsp::note::hz_of;

    fn sung(hz: f32) -> Pitch {
        Pitch { hz, clarity: 0.95, level_db: -20.0 }
    }

    fn quiet() -> Pitch {
        Pitch { hz: 0.0, clarity: 0.0, level_db: -90.0 }
    }

    #[test]
    fn notes_and_score() {
        let mut v = Voice::new(440.0);
        let mut t = 0.0;
        let mut step = |v: &mut Voice, p: Pitch| {
            v.push(p, t);
            t += 0.01;
        };
        // A3, 5 cents sharp, half a second.
        for _ in 0..50 {
            step(&mut v, sung(hz_of(57.05, 440.0)));
        }
        assert_eq!(v.singing().map(|s| s.midi), Some(57));
        assert!(v.now().is_some_and(|(_, n)| n.name() == "A3" && (n.cents - 5.0).abs() < 0.1));
        // A brief slip to the next semitone is no note.
        for _ in 0..5 {
            step(&mut v, sung(hz_of(58.0, 440.0)));
        }
        assert_eq!(v.singing().map(|s| s.midi), Some(57));
        // Then B3, 30 cents flat; then silence ends it.
        for _ in 0..50 {
            step(&mut v, sung(hz_of(58.7, 440.0)));
        }
        for _ in 0..10 {
            step(&mut v, quiet());
        }
        assert!(v.singing().is_none() && v.now().is_none());
        let notes: Vec<(i32, i32)> = v.notes.iter().map(|s| (s.midi, s.mean.round() as i32)).collect();
        assert_eq!(notes, [(57, 5), (59, -30)]);
        // In tune: A3's 50 points; within 25: the same; B3 is 30 off. The
        // median makes the turn to B3 a few points late.
        let (good, fair) = v.session.percent().unwrap();
        assert!((good - 50.0).abs() < 3.0 && good == fair, "{good} {fair}");
        assert_eq!(v.last_note().unwrap().midi, 59);
        assert!(v.readout().starts_with("voice —"));
        v.reset();
        assert!(v.session.percent().is_none() && v.notes.is_empty());
    }

    #[test]
    fn the_median_steadies_a_glitch() {
        let mut v = Voice::new(440.0);
        for i in 0..20 {
            let hz = if i == 10 { 880.0 } else { 440.0 };
            v.push(sung(hz), i as f64 * 0.01);
        }
        assert!(v.trail.iter().all(|p| p.hz == Some(440.0)));
        assert_eq!(v.notes.len() + v.singing().iter().count(), 1);
    }
}
