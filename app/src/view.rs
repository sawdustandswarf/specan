//! The analyser's display: the spectrum on a frequency axis (log or linear)
//! against dBFS, its held peaks, a grid with labels, the strongest peak
//! marked, a readout under the pointer, and a status line; and the keys
//! and mouse that change it. All of it vector graphics on a [`Canvas`].

use specan_dsp::pitch::Tracker;
use specan_dsp::{Analyser, Window};
use termmd_surface::Input;
use termmd_surface::input::{Key, KeyEventType, MouseAction, MouseButton};
use view2dplus_vector::{Align, Canvas, Font, Paint, Path, Pt, Rect, Stroke};

use std::time::{Duration, Instant};

use crate::feed::Feed;
use crate::scope::Scope;
use crate::source::Source;
use crate::voice::{self, Voice};
use crate::waterfall::{self, Waterfall};

/// What an input did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Quit,
    Redraw,
    Same,
}

/// Which samples are analysed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Left and right, averaged.
    Mix,
    Left,
    Right,
}

impl Channel {
    fn name(self) -> &'static str {
        match self {
            Channel::Mix => "L+R",
            Channel::Left => "left",
            Channel::Right => "right",
        }
    }
}

const SIZES: [usize; 7] = [1024, 2048, 4096, 8192, 16384, 32768, 65536];
/// Analysis may take this long a frame; what doesn't fit waits (the backlog).
const BUDGET: Duration = Duration::from_millis(8);
/// The FFT size auto changes no oftener than this.
const RESIZE_EVERY: Duration = Duration::from_millis(1500);
const AVERAGES: [f32; 5] = [0.0, 0.05, 0.2, 0.5, 2.0];
const RANGES: [f32; 6] = [40.0, 60.0, 80.0, 100.0, 120.0, 160.0];

/// Colours, dark.
pub(crate) mod ink {
    use view2dplus_vector::Color;
    pub fn background() -> Color {
        Color::rgb(0x0b0e14)
    }
    pub fn plot() -> Color {
        Color::rgb(0x11161f)
    }
    pub fn grid() -> Color {
        Color::rgb(0x8899bb).alpha(0.16)
    }
    pub fn grid_minor() -> Color {
        Color::rgb(0x8899bb).alpha(0.07)
    }
    pub fn label() -> Color {
        Color::rgb(0x8a95a8)
    }
    pub fn text() -> Color {
        Color::rgb(0xd5dbe6)
    }
    pub fn trace() -> Color {
        Color::rgb(0x4fc3f7)
    }
    pub fn held() -> Color {
        Color::rgb(0xffb74d)
    }
    pub fn accent() -> Color {
        Color::rgb(0xff6e91)
    }
}

#[derive(Debug)]
pub struct View {
    pub analyser: Analyser,
    pub channel: Channel,
    pub log: bool,
    /// The frequency span shown, Hz.
    pub span: (f32, f32),
    /// The top of the dB axis, and how many dB it shows.
    pub top: f32,
    pub range: f32,
    pub hold: bool,
    pub frozen: bool,
    pub help: bool,
    /// The time plot, and whether it is shown under the spectrum.
    pub scope: Scope,
    pub show_scope: bool,
    /// The spectrum's history, and whether it is shown under the spectrum.
    pub waterfall: Waterfall,
    pub show_waterfall: bool,
    pointer: Option<Pt>,
    /// A drag panning the frequency axis: where it was last.
    drag: Option<f32>,
    /// The plot's rectangle at the last draw, for the mouse.
    plot: Rect,
    /// Every frame of the source, analysed in turn.
    pub feed: Feed,
    /// The newest samples, mono, for the time plot.
    mono: Vec<f32>,
    /// The FFT size chosen by how fast analysis goes: larger while the CPU
    /// keeps up easily, smaller when it doesn't.
    pub auto_size: bool,
    resized: Instant,
    was_frozen: bool,
    /// Frames shown a second, as the display loop measures it.
    pub fps: Option<f32>,
    /// A singer followed: the pitch of every 10 ms, and what it makes.
    pub tracker: Tracker,
    pub voice: Voice,
    /// The voice's pitch drawn over the waterfall, in the detailed view.
    pub pitch_on_waterfall: bool,
    /// The singing view: the tuner, the score and the trail, nothing else.
    pub sing: bool,
}

impl View {
    /// For `channels` channels at `rate`; `size` the FFT's, or where auto
    /// starts.
    pub fn new(size: usize, rate: f32, channels: usize, window: Window, log: bool) -> View {
        let mut v = View {
            analyser: Analyser::new(size, rate, window),
            channel: Channel::Mix,
            log,
            span: (0.0, 0.0),
            top: 0.0,
            range: 100.0,
            hold: true,
            frozen: false,
            help: false,
            scope: Scope::new(rate),
            show_scope: true,
            waterfall: Waterfall::new(),
            show_waterfall: true,
            pointer: None,
            drag: None,
            plot: Rect::default(),
            feed: Feed::new(channels, rate),
            mono: Vec::new(),
            auto_size: true,
            resized: Instant::now(),
            was_frozen: false,
            fps: None,
            tracker: Tracker::new(rate),
            voice: Voice::new(440.0),
            pitch_on_waterfall: true,
            sing: false,
        };
        v.full_span();
        v
    }

    fn nyquist(&self) -> f32 {
        self.analyser.rate() / 2.0
    }

    /// The lowest frequency the axis may show.
    fn floor_hz(&self) -> f32 {
        if self.log { 10.0 } else { 0.0 }
    }

    pub fn full_span(&mut self) {
        let hi = self.nyquist().min(20000.0);
        self.span = (if self.log { 20.0 } else { 0.0 }, hi);
    }

    /// Take the frames come since, `t` on the source's clock, and analyse
    /// every one; then, in auto, size the FFT by how that went.
    pub fn update(&mut self, source: &Source, t: f64) {
        if self.frozen {
            self.was_frozen = true;
            return;
        }
        if std::mem::take(&mut self.was_frozen) {
            // Frozen frames were skipped on purpose, not lost.
            self.feed.restart();
        }
        let n = self.analyser.size();
        let need = self.scope.frames_needed();
        self.feed.pull(source, t, n.max(need).max(self.tracker.window()));
        let rows = &mut self.waterfall;
        let rate = self.analyser.rate() as f64;
        self.feed.analyse(&mut self.analyser, self.channel, BUDGET, |a, dt, frame| {
            rows.gather(a.spectrum(), dt, frame as f64 / rate)
        });
        let (voice, rate) = (&mut self.voice, self.analyser.rate() as f64);
        self.feed.track(&mut self.tracker, self.channel, BUDGET / 2, |p, frame| voice.push(p, frame as f64 / rate));
        // Rows gathered become columns on the spectrum's axis, once it has
        // one (after the first draw); until then they wait.
        if self.plot.w >= 1.0 {
            for (t, bins) in self.waterfall.take_ready() {
                let axis = self.axis();
                let (x0, cols) = axis.columns();
                let db =
                    (0..cols).map(|i| self.level_between(&bins, (x0 + i as i64) as f32, (x0 + i as i64 + 1) as f32));
                let db = db.collect();
                self.waterfall.push(axis, db, t);
            }
        }
        self.feed.latest(need, self.channel, &mut self.mono);
        // Kept for the largest FFT, so a larger size has a block at once.
        self.feed.trim(need.max(SIZES[SIZES.len() - 1]));
        if self.auto_size && self.resized.elapsed() >= RESIZE_EVERY {
            let (load, backlog) = (self.feed.load + self.feed.pitch_load, self.feed.backlog as usize);
            let i = SIZES.iter().position(|&s| s == n).unwrap_or(3);
            // Doubling about doubles the load (the hop stays): grow only
            // well under the line where it would shrink again.
            if load < 0.2 && backlog < self.feed.hop(n) && i + 1 < SIZES.len() {
                self.set_size(SIZES[i + 1]);
            } else if (load > 0.5 || backlog > self.analyser.rate() as usize / 4) && i > 0 {
                self.set_size(SIZES[i - 1]);
            }
        }
    }

    fn set_size(&mut self, size: usize) {
        let a = &self.analyser;
        let mut b = Analyser::new(size, a.rate(), a.window());
        b.average = a.average;
        b.fall = a.fall;
        self.analyser = b;
        self.resized = Instant::now();
        // The load measured was the old size's.
        self.feed.load = 0.0;
        self.feed.rewind(size);
    }

    /// x of frequency `hz` in the plot.
    fn x_of(&self, hz: f32) -> f32 {
        let (lo, hi) = self.span;
        let t = if self.log { (hz.max(1e-3) / lo).ln() / (hi / lo).ln() } else { (hz - lo) / (hi - lo) };
        self.plot.x + t * self.plot.w
    }

    fn hz_of(&self, x: f32) -> f32 {
        let (lo, hi) = self.span;
        let t = (x - self.plot.x) / self.plot.w;
        if self.log { lo * (hi / lo).powf(t) } else { lo + t * (hi - lo) }
    }

    fn y_of(&self, db: f32) -> f32 {
        self.plot.y + (self.top - db) / self.range * self.plot.h
    }

    fn db_of(&self, y: f32) -> f32 {
        self.top - (y - self.plot.y) / self.plot.h * self.range
    }

    /// Zoom the frequency axis by `f` (below 1: in) about `hz`.
    fn zoom(&mut self, hz: f32, f: f32) {
        let (lo, hi) = self.span;
        let (lo, hi) = if self.log {
            (hz * (lo / hz).powf(f), hz * (hi / hz).powf(f))
        } else {
            (hz + (lo - hz) * f, hz + (hi - hz) * f)
        };
        self.set_span(lo, hi);
    }

    /// Show `lo` to `hi`, kept within what there is and not too narrow.
    fn set_span(&mut self, lo: f32, hi: f32) {
        let (min, max) = (self.floor_hz(), self.nyquist());
        let narrowest = if self.log { 1.25 } else { 8.0 * self.analyser.bin_hz(1.0) };
        let wide = |lo: f32, hi: f32| if self.log { hi / lo >= narrowest } else { hi - lo >= narrowest };
        if !wide(lo, hi) || !(lo.is_finite() && hi.is_finite()) {
            return;
        }
        // Moved back inside without changing its width, where it can be.
        let (lo, hi) = if self.log {
            let r = (hi / lo).min(max / min.max(1.0));
            let lo = lo.max(min).min(max / r);
            (lo, lo * r)
        } else {
            let w = (hi - lo).min(max - min);
            let lo = lo.max(min).min(max - w);
            (lo, lo + w)
        };
        self.span = (lo, hi);
    }

    /// Pan the frequency axis by `dx` pixels.
    fn pan(&mut self, dx: f32) {
        let (lo, hi) = self.span;
        let t = -dx / self.plot.w.max(1.0);
        if self.log {
            let k = (hi / lo).powf(t);
            self.set_span(lo * k, hi * k);
        } else {
            let d = (hi - lo) * t;
            self.set_span(lo + d, hi + d);
        }
    }

    pub fn input(&mut self, input: &Input) -> Step {
        match input {
            Input::Key(k) if k.event != KeyEventType::Release => {
                let c = match (&k.key, k.text.as_deref()) {
                    (_, Some(t)) if t.chars().count() == 1 && !k.mods.ctrl && !k.mods.alt => {
                        Key::Char(t.chars().next().expect("one"))
                    }
                    (key, _) => *key,
                };
                self.key(c)
            }
            Input::Mouse(m) => {
                let p = Pt::new(m.x as f32, m.y as f32);
                match m.action {
                    MouseAction::Motion(held) => {
                        self.pointer = Some(p);
                        if let (Some(MouseButton::Left | MouseButton::Middle), Some(from)) = (held, self.drag) {
                            self.pan(p.x - from);
                            self.drag = Some(p.x);
                        }
                        Step::Redraw
                    }
                    MouseAction::Press(MouseButton::Left | MouseButton::Middle) if self.plot.contains(p) => {
                        self.drag = Some(p.x);
                        Step::Same
                    }
                    MouseAction::Release(_) => {
                        self.drag = None;
                        Step::Same
                    }
                    MouseAction::Wheel(_, dy) if dy != 0 && self.scope.rect.is_some_and(|r| r.contains(p)) => {
                        self.scope.sweep(dy > 0);
                        Step::Redraw
                    }
                    MouseAction::Wheel(_, dy) if dy != 0 => {
                        let at = if self.plot.contains(p) {
                            self.hz_of(p.x)
                        } else {
                            self.hz_of(self.plot.x + self.plot.w / 2.0)
                        };
                        self.zoom(at, if dy < 0 { 0.8 } else { 1.25 });
                        Step::Redraw
                    }
                    _ => Step::Same,
                }
            }
            Input::Focus(false) => {
                self.pointer = None;
                self.drag = None;
                Step::Redraw
            }
            _ => Step::Same,
        }
    }

    fn key(&mut self, key: Key) -> Step {
        let cycle = |list: &[f32], v: f32| list[(list.iter().position(|&x| x == v).unwrap_or(0) + 1) % list.len()];
        match key {
            Key::Char('q') | Key::Escape => return Step::Quit,
            Key::Char(' ') => self.frozen = !self.frozen,
            Key::Char('w') => {
                let w = self.analyser.window().next();
                self.analyser.set_window(w);
            }
            Key::Char('[') | Key::Char(']') => {
                let i = SIZES.iter().position(|&s| s == self.analyser.size()).unwrap_or(3);
                let j = if key == Key::Char(']') { (i + 1).min(SIZES.len() - 1) } else { i.saturating_sub(1) };
                self.set_size(SIZES[j]);
                self.auto_size = false;
            }
            Key::Char('a') => self.analyser.average = cycle(&AVERAGES, self.analyser.average),
            Key::Char('h') => self.hold = !self.hold,
            Key::Char('r') => {
                self.analyser.reset();
                self.waterfall.clear();
                self.voice.reset();
            }
            Key::Char('p') => self.sing = !self.sing,
            Key::Char('n') => self.pitch_on_waterfall = !self.pitch_on_waterfall,
            Key::Char('l') => {
                self.log = !self.log;
                self.full_span();
            }
            Key::Char('f') => self.full_span(),
            Key::Char('c') => {
                self.channel = match self.channel {
                    Channel::Mix => Channel::Left,
                    Channel::Left => Channel::Right,
                    Channel::Right => Channel::Mix,
                }
            }
            Key::Up => self.top = (self.top + 10.0).min(40.0),
            Key::Down => self.top = (self.top - 10.0).max(-100.0),
            Key::Char('+') | Key::Char('=') => {
                let i = RANGES.iter().position(|&r| r == self.range).unwrap_or(3);
                self.range = RANGES[i.saturating_sub(1)];
            }
            Key::Char('-') => {
                let i = RANGES.iter().position(|&r| r == self.range).unwrap_or(3);
                self.range = RANGES[(i + 1).min(RANGES.len() - 1)];
            }
            Key::Char('?') => self.help = !self.help,
            Key::Char('t') => self.show_scope = !self.show_scope,
            Key::Char('g') => self.show_waterfall = !self.show_waterfall,
            Key::Char(',') | Key::Char('<') => self.scope.sweep(false),
            Key::Char('.') | Key::Char('>') => self.scope.sweep(true),
            Key::Char('v') => self.scope.next_gain(),
            Key::Char('m') => self.scope.next_trigger(),
            Key::Char('s') => {
                self.auto_size = !self.auto_size;
                self.resized = Instant::now();
            }
            _ => return Step::Same,
        }
        Step::Redraw
    }

    /// The frequency axis now, for the waterfall.
    fn axis(&self) -> waterfall::Axis {
        waterfall::Axis { lo: self.span.0, hi: self.span.1, log: self.log, x: self.plot.x, w: self.plot.w }
    }

    /// The level of `levels` (per bin) between pixels `x0` and `x1` across:
    /// the loudest bin there, or between bins where that is narrower than
    /// one.
    fn level_between(&self, levels: &[f32], x0: f32, x1: f32) -> f32 {
        let a = &self.analyser;
        let last = (levels.len() - 1) as f32;
        let (b0, b1) = (a.hz_bin(self.hz_of(x0)).max(0.0), a.hz_bin(self.hz_of(x1)).min(last));
        if b1 - b0 >= 1.0 {
            (b0.ceil() as usize..=b1.floor() as usize).map(|k| levels[k]).fold(f32::NEG_INFINITY, f32::max)
        } else {
            let b = a.hz_bin(self.hz_of((x0 + x1) / 2.0)).clamp(0.0, last);
            let (k, t) = (b.floor() as usize, b.fract());
            let next = levels[(k + 1).min(levels.len() - 1)];
            levels[k] + (next - levels[k]) * t
        }
    }

    /// The level at each pixel column of the plot from `levels` (per bin),
    /// as points to draw.
    fn columns(&self, levels: &[f32]) -> Vec<Pt> {
        let n = self.plot.w.ceil().max(1.0) as usize;
        let half = self.plot.w / n as f32 / 2.0;
        (0..=n)
            .map(|i| {
                let x = self.plot.x + i as f32 * self.plot.w / n as f32;
                let db = self.level_between(levels, x - half, x + half);
                // Below the scale (silence reads -200 dB) it lies on the floor, still seen.
                Pt::new(x, self.y_of(db).clamp(self.plot.y - 2.0, self.plot.bottom() - 1.0))
            })
            .collect()
    }

    /// Draw it all on `c`. Without a font, no text.
    pub fn draw(&mut self, c: &mut Canvas, font: Option<&Font>, source: &str, error: Option<&str>) {
        let (w, h) = (c.width as f32, c.height as f32);
        // Text size by the pane's size, within reason.
        let fs = (w.min(h * 1.6) / 55.0).clamp(10.0, 16.0);
        c.clip(None);
        c.clear(ink::background());
        let pad = fs * 0.8;
        let left = if font.is_some() { fs * 3.6 } else { pad };
        // Room for two lines over the plot: the status and the monitor.
        let top = if font.is_some() { fs * 3.4 } else { pad };
        let bottom = if font.is_some() { fs * 2.0 } else { pad };
        let full = Rect::new(left, top, (w - left - pad).max(1.0), (h - top - bottom).max(1.0));
        // Split: the spectrum, its frequency labels, the waterfall on the
        // same axis, then the time plot; each only where it has room.
        let gap = if font.is_some() { fs * 2.2 } else { pad };
        self.scope.rect = None;
        self.waterfall.rect = None;
        if self.sing {
            self.draw_sing(c, font, fs, full);
            if let Some(f) = font {
                let status = format!("singing  ·  A4 = {:.0} Hz  ·  p all panels  ·  ? keys", self.voice.a4);
                self.header(c, f, fs, pad, left, source, &status, false);
            }
            return;
        }
        let (spectrum, falls, scope) = layout(full, gap, fs, [self.show_waterfall, self.show_scope]);
        self.plot = spectrum;
        if let Some(r) = scope {
            let pointer = self.pointer;
            self.scope.draw(c, font, fs, r, &self.mono, pointer);
        }
        if let Some(r) = falls {
            let (axis, pointer) = (self.axis(), self.pointer);
            self.waterfall.draw(c, font, fs, r, axis, (self.top - self.range, self.top), pointer);
            if self.pitch_on_waterfall {
                self.voice.draw_note_lines(c, font, fs, r, &axis);
                if let Some(newest) = self.waterfall.newest() {
                    self.voice.draw_on_waterfall(c, r, &axis, newest, waterfall::ROW_SECONDS);
                }
            }
        }
        let plot = self.plot;
        let mut bg = Path::new();
        bg.rounded_rect(plot.inset(-1.0), 4.0);
        c.fill(&bg, ink::plot());

        self.grid(c, font, fs);

        c.clip(Some(plot));
        // The held peaks, behind the spectrum.
        if self.hold {
            let pts = self.columns(self.analyser.held());
            let mut p = Path::new();
            p.polyline(pts);
            c.stroke(&p, &Stroke::new(1.0), ink::held().alpha(0.75));
        }
        // The spectrum: an area shaded down to the floor, and its line.
        let pts = self.columns(self.analyser.spectrum());
        let mut area = Path::new();
        area.move_to(plot.x, plot.bottom() + 2.0);
        for p in &pts {
            area.line_to(p.x, p.y);
        }
        area.line_to(plot.right(), plot.bottom() + 2.0).close();
        let shade = Paint::vertical(plot.y, ink::trace().alpha(0.45), plot.bottom(), ink::trace().alpha(0.03));
        c.fill(&area, shade);
        let mut line = Path::new();
        line.polyline(pts);
        c.stroke(&line, &Stroke::new(1.6), ink::trace());

        // The voice's pitch: its fundamental, and harmonics ticked at the top.
        if let Some((hz, n)) = self.voice.now() {
            let colour = voice::accuracy(n.cents);
            for h in 1..=8 {
                let x = self.x_of(hz * h as f32);
                if x < plot.x || x > plot.right() {
                    continue;
                }
                if h == 1 {
                    c.line(Pt::new(x, plot.y), Pt::new(x, plot.bottom()), 1.5, colour.alpha(0.55));
                    if let Some(f) = font {
                        let label = format!("{} {:+.0}¢", n.name(), n.cents);
                        c.text(f, &label, fs * 0.9, Pt::new(x + fs * 0.4, plot.y + fs * 2.6), Align::Left, colour);
                    }
                } else {
                    c.line(Pt::new(x, plot.y), Pt::new(x, plot.y + fs * 0.8), 1.5, colour.alpha(0.6));
                }
            }
        }

        // The strongest peak, marked.
        let peak = self.analyser.peak(self.span.0.max(10.0)).filter(|p| p.db > self.top - self.range);
        if let Some(pk) = peak.filter(|p| p.hz <= self.span.1) {
            let at = Pt::new(self.x_of(pk.hz), self.y_of(pk.db));
            let mut d = Path::new();
            let r = fs * 0.35;
            d.move_to(at.x, at.y - r * 2.6).line_to(at.x + r, at.y - r * 1.2).line_to(at.x - r, at.y - r * 1.2).close();
            c.fill(&d, ink::accent());
            if let Some(f) = font {
                // Beside the marker, on the side with room.
                let label = format!("{}  {:.1} dB", hz_text(pk.hz, true), pk.db);
                let tw = f.width(&label, fs);
                let y = at.y - r * 1.9 + f.cap_height(fs) / 2.0;
                let x = if at.x + r * 2.0 + tw < plot.right() - 4.0 { at.x + r * 2.0 } else { at.x - r * 2.0 - tw };
                c.text(f, &label, fs, Pt::new(x, y.max(plot.y + fs * 1.2)), Align::Left, ink::accent());
            }
        }

        // Nothing on the scale: say so, rather than show an empty plot.
        let floor = self.top - self.range;
        if let Some(f) = font
            && self.analyser.spectrum().iter().all(|&d| d <= floor)
        {
            let msg = format!("silence: nothing above {floor:.0} dBFS (is anything playing?)");
            let at = Pt::new(plot.x + plot.w / 2.0, plot.y + plot.h / 2.0);
            c.text(f, &msg, fs, at, Align::Center, ink::label());
        }

        // The pointer's readout.
        if let Some(p) = self.pointer.filter(|p| plot.contains(*p)) {
            c.line(Pt::new(p.x, plot.y), Pt::new(p.x, plot.bottom()), 1.0, ink::text().alpha(0.35));
            if let Some(f) = font {
                let hz = self.hz_of(p.x);
                let k = self.analyser.hz_bin(hz).round() as usize;
                let level = self.analyser.spectrum().get(k).copied().unwrap_or(f32::NAN);
                let text = format!("{}  {:.1} dB  (axis {:.1} dB)", hz_text(hz, true), level, self.db_of(p.y));
                tag(c, f, &text, fs, Pt::new(p.x, plot.bottom() - fs * 0.6), plot);
            }
        }
        c.clip(None);

        let Some(f) = font else { return };
        // Status: what is analysed, and how.
        let a = &self.analyser;
        let avg = if a.average == 0.0 { "no avg".into() } else { format!("avg {} s", a.average) };
        let status = format!(
            "{}  ·  {} kHz  ·  FFT {}{}  ·  {:.1} Hz/bin  ·  {}  ·  {}{}  ·  ? keys",
            self.channel.name(),
            a.rate() / 1000.0,
            a.size(),
            if self.auto_size { " auto" } else { "" },
            a.bin_hz(1.0),
            a.window().name(),
            avg,
            if self.frozen { "  ·  FROZEN" } else { "" },
        );
        self.header(c, f, fs, pad, left, source, &status, true);
        if let Some(e) = error {
            c.text(f, e, fs, Pt::new(plot.x + 8.0, plot.y + fs * 1.6), Align::Left, ink::accent());
        }
        if self.help {
            self.help_box(c, f, fs);
        }
    }

    /// The two lines over the panels: the source's name and `status`; under
    /// them the monitor on the right, and (`readout`) the voice on the left
    /// where it fits.
    #[allow(clippy::too_many_arguments)]
    fn header(
        &self,
        c: &mut Canvas,
        f: &Font,
        fs: f32,
        pad: f32,
        left: f32,
        source: &str,
        status: &str,
        readout: bool,
    ) {
        let base = fs * 1.4;
        let sx = c.width as f32 - pad;
        c.text(f, status, fs * 0.9, Pt::new(sx, base), Align::Right, ink::label());
        // The source's name in what room is left, cut short with an ellipsis.
        let room = sx - f.width(status, fs * 0.9) - fs * 1.5 - left;
        let mut name = source.to_string();
        if f.width(&name, fs) > room {
            while !name.is_empty() && f.width(&format!("{}…", name.trim_end()), fs) > room {
                name.pop();
            }
            name = format!("{}…", name.trim_end());
        }
        c.text(f, &name, fs, Pt::new(left, base), Align::Left, ink::text());
        let monitor_x = self.monitor(c, f, fs, Pt::new(sx, base + fs * 1.3));
        if readout {
            let colour = self.voice.now().map_or(ink::label(), |(_, n)| voice::accuracy(n.cents));
            let text = self.voice.readout();
            let size = fs * 0.8;
            let short = text.split("  ·  ").next().unwrap_or("").to_string();
            let room = monitor_x - fs * 1.5 - left;
            if let Some(t) = [text, short].into_iter().find(|t| f.width(t, size) <= room) {
                c.text(f, &t, size, Pt::new(left, base + fs * 1.3), Align::Left, colour);
            }
        }
    }

    /// The singing view in `full`: the tuner and the score over the trail.
    fn draw_sing(&mut self, c: &mut Canvas, font: Option<&Font>, fs: f32, full: Rect) {
        let Some(f) = font else {
            self.voice.draw_trail(c, None, fs, full);
            return;
        };
        let gap = fs * 1.2;
        let upper = (full.h * 0.45).max(fs * 9.0).min(full.h - fs * 6.0).max(full.h * 0.3);
        let tw = ((full.w - gap) * 0.58).max(full.w * 0.5);
        let tuner = Rect::new(full.x, full.y, tw, upper);
        let score = Rect::new(tuner.right() + gap, full.y, full.right() - tuner.right() - gap, upper);
        self.voice.draw_tuner(c, f, fs, tuner);
        self.voice.draw_score(c, f, fs, score);
        let trail = Rect::new(full.x, full.y + upper + gap, full.w, full.h - upper - gap);
        self.voice.draw_trail(c, font, fs, trail);
    }

    /// The monitor line, right-aligned at `at`: frames a second, the rate
    /// sound comes at, the backlog, the load, and frames lost (in red once
    /// any are).
    fn monitor(&self, c: &mut Canvas, f: &Font, fs: f32, at: Pt) -> f32 {
        let size = fs * 0.8;
        let rate = self.analyser.rate();
        let ms = |frames: u64| frames as f32 * 1000.0 / rate;
        let lost = self.feed.lost;
        let lost_text = if lost == 0 { "lost 0".to_string() } else { format!("lost {lost} ({:.0} ms)", ms(lost)) };
        let lost_ink = if lost == 0 { ink::label() } else { ink::accent() };
        c.text(f, &lost_text, size, at, Align::Right, lost_ink);
        let fps = self.fps.map_or("— fps".to_string(), |v| format!("{v:.0} fps"));
        let input = self.feed.input_rate.map_or("in —".to_string(), |r| format!("in {:.2} kHz", r / 1000.0));
        let rest = format!(
            "{fps}  ·  {input}  ·  backlog {:.0} ms  ·  load {:.1}%  ·  ",
            ms(self.feed.backlog),
            (self.feed.load + self.feed.pitch_load) * 100.0,
        );
        let x = at.x - f.width(&lost_text, size);
        c.text(f, &rest, size, Pt::new(x, at.y), Align::Right, ink::label().alpha(0.85));
        x - f.width(&rest, size)
    }

    fn grid(&self, c: &mut Canvas, font: Option<&Font>, fs: f32) {
        let plot = self.plot;
        // dB: every 10, or 20 over a wide range.
        let step = if self.range > 100.0 { 20.0 } else { 10.0 };
        let mut db = (self.top / step).floor() * step;
        while db >= self.top - self.range - 0.01 {
            let y = self.y_of(db);
            c.line(Pt::new(plot.x, y), Pt::new(plot.right(), y), 1.0, ink::grid());
            if let Some(f) = font {
                let at = Pt::new(plot.x - fs * 0.5, y + f.cap_height(fs * 0.85) / 2.0);
                c.text(f, &format!("{db:.0}"), fs * 0.85, at, Align::Right, ink::label());
            }
            db -= step;
        }
        if let Some(f) = font {
            let at = Pt::new(plot.x + fs * 0.5, plot.y + fs * 1.2);
            c.text(f, "dBFS", fs * 0.8, at, Align::Left, ink::label().alpha(0.7));
        }
        // Frequency: decades and 2, 5 on a log axis (1 to 9 faintly); round
        // steps on a linear one. Labels only where they fit.
        let (lo, hi) = self.span;
        let mut lines: Vec<(f32, bool)> = Vec::new();
        if self.log {
            let mut decade = 10f32.powf(lo.log10().floor());
            while decade <= hi {
                for m in 1..10 {
                    let f = decade * m as f32;
                    if f >= lo && f <= hi {
                        lines.push((f, matches!(m, 1 | 2 | 5)));
                    }
                }
                decade *= 10.0;
            }
        } else {
            let step = nice_step((hi - lo) / (plot.w / (fs * 6.0)).max(1.0));
            let mut f = (lo / step).ceil() * step;
            while f <= hi {
                lines.push((f, true));
                f += step;
            }
        }
        let mut last_label = f32::NEG_INFINITY;
        for (f, major) in lines {
            let x = self.x_of(f);
            let ink = if major { ink::grid() } else { ink::grid_minor() };
            c.line(Pt::new(x, plot.y), Pt::new(x, plot.bottom()), 1.0, ink);
            let Some(font) = font.filter(|_| major) else { continue };
            let text = hz_text(f, false);
            let tw = font.width(&text, fs * 0.85);
            if x - tw / 2.0 > last_label + fs * 0.6 && x + tw / 2.0 < c.width as f32 {
                c.text(font, &text, fs * 0.85, Pt::new(x, plot.bottom() + fs * 1.3), Align::Center, ink::label());
                last_label = x + tw / 2.0;
            }
        }
    }

    fn help_box(&self, c: &mut Canvas, f: &Font, fs: f32) {
        const KEYS: [(&str, &str); 21] = [
            ("space", "freeze"),
            ("w", "window"),
            ("[ ]", "FFT size, fixed"),
            ("s", "FFT size: auto, by CPU, to 65536"),
            ("a", "averaging"),
            ("h / r", "held peaks / reset: them, waterfall, score"),
            ("c", "channel: L+R, left, right"),
            ("l", "log / linear frequency"),
            ("wheel, drag", "zoom, pan frequency"),
            ("f", "full span"),
            ("↑ ↓", "top of the scale"),
            ("+ -", "dB range"),
            ("p", "singing view: tuner, score, pitch"),
            ("n", "pitch and note lines on the waterfall"),
            ("g", "waterfall"),
            ("t", "time plot"),
            (", .  wheel", "its sweep"),
            ("v", "its gain: auto, ×1 … ×1000"),
            ("m", "its trigger: auto, normal, off"),
            ("?", "this"),
            ("q", "quit"),
        ];
        let line = fs * 1.45;
        let col = fs * 7.0;
        let bw = col + fs * 14.0;
        let bh = line * (KEYS.len() as f32 + 0.8);
        let r =
            Rect::new(self.plot.right() - bw - fs, self.plot.y + fs, bw, bh.min(c.height as f32 - self.plot.y - fs));
        let mut p = Path::new();
        p.rounded_rect(r, fs * 0.5);
        c.fill(&p, ink::background().alpha(0.92));
        c.stroke(&p, &Stroke::new(1.0), ink::grid());
        for (i, (k, what)) in KEYS.iter().enumerate() {
            let y = r.y + line * (i as f32 + 1.0);
            c.text(f, k, fs * 0.9, Pt::new(r.x + col - fs * 0.5, y), Align::Right, ink::trace());
            c.text(f, what, fs * 0.9, Pt::new(r.x + col + fs * 0.5, y), Align::Left, ink::text());
        }
    }
}

/// Where the panels go in `full`: the spectrum; under its frequency labels
/// (`gap`), those `on` of the waterfall and the time plot, in that order. A
/// panel too small to read is left out (the time plot first); the spectrum
/// takes its share of what is left.
fn layout(full: Rect, gap: f32, fs: f32, on: [bool; 2]) -> (Rect, Option<Rect>, Option<Rect>) {
    const SPECTRUM: f32 = 0.42;
    const WEIGHT: [f32; 2] = [0.28, 0.30];
    const MIN_LINES: [f32; 2] = [3.0, 4.0];
    const DROP: [usize; 2] = [1, 0];
    let between = fs * 1.6; // the time plot has no labels above
    let mut on = on;
    loop {
        let shown = on.iter().filter(|&&o| o).count();
        let room = full.h - if shown > 0 { gap } else { 0.0 } - between * shown.saturating_sub(1) as f32;
        let total = SPECTRUM + (0..2).filter(|&i| on[i]).map(|i| WEIGHT[i]).sum::<f32>();
        let h = |i: usize| room * WEIGHT[i] / total;
        if let Some(&i) = DROP.iter().find(|&&i| on[i] && h(i) < fs * MIN_LINES[i]) {
            on[i] = false;
            continue;
        }
        let spectrum = Rect::new(full.x, full.y, full.w, room * SPECTRUM / total);
        let mut y = spectrum.bottom() + gap;
        let mut out = [None; 2];
        for i in (0..2).filter(|&i| on[i]) {
            out[i] = Some(Rect::new(full.x, y, full.w, h(i)));
            y += h(i) + between;
        }
        return (spectrum, out[0], out[1]);
    }
}

/// A label in a box, centred above `at`, kept inside `bounds`.
pub(crate) fn tag(c: &mut Canvas, f: &Font, text: &str, fs: f32, at: Pt, bounds: Rect) {
    let tw = f.width(text, fs * 0.9);
    let (bw, bh) = (tw + fs, fs * 1.6);
    let x = (at.x - bw / 2.0).clamp(bounds.x + 2.0, (bounds.right() - bw - 2.0).max(bounds.x + 2.0));
    let r = Rect::new(x, at.y - bh, bw, bh);
    let mut p = Path::new();
    p.rounded_rect(r, fs * 0.4);
    c.fill(&p, ink::background().alpha(0.88));
    c.stroke(&p, &Stroke::new(1.0), ink::text().alpha(0.25));
    c.text(
        f,
        text,
        fs * 0.9,
        Pt::new(r.x + fs * 0.5, r.y + bh / 2.0 + f.cap_height(fs * 0.9) / 2.0),
        Align::Left,
        ink::text(),
    );
}

/// A step of 1, 2 or 5 times a power of ten, at least `raw`.
pub(crate) fn nice_step(raw: f32) -> f32 {
    let p = 10f32.powf(raw.max(1e-3).log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * p).find(|&s| s >= raw).unwrap_or(10.0 * p)
}

/// A frequency for people: "440 Hz", "1.25 kHz"; `precise` keeps decimals
/// that axis labels would drop.
pub(crate) fn hz_text(hz: f32, precise: bool) -> String {
    if hz >= 1000.0 {
        let k = hz / 1000.0;
        if precise {
            format!("{k:.2} kHz")
        } else if k.fract().abs() < 1e-3 {
            format!("{k:.0}k")
        } else {
            format!("{k:.1}k")
        }
    } else if precise {
        format!("{hz:.1} Hz")
    } else {
        format!("{hz:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_round_trip() {
        let mut v = View::new(4096, 48000.0, 2, Window::Hann, true);
        v.plot = Rect::new(10.0, 10.0, 500.0, 300.0);
        assert_eq!(v.span, (20.0, 20000.0));
        for hz in [20.0, 1000.0, 20000.0] {
            assert!((v.hz_of(v.x_of(hz)) - hz).abs() / hz < 1e-4);
        }
        assert!((v.x_of(20.0) - 10.0).abs() < 1e-3 && (v.x_of(20000.0) - 510.0).abs() < 1e-2);
        assert!((v.db_of(v.y_of(-37.0)) + 37.0).abs() < 1e-3);
        // Zooming in about 1 kHz keeps it where it was.
        let x = v.x_of(1000.0);
        v.zoom(1000.0, 0.5);
        assert!((v.x_of(1000.0) - x).abs() < 0.5);
        assert!(v.span.1 / v.span.0 < 1000.0);
        // Out past everything: the whole axis, and no further.
        for _ in 0..20 {
            v.zoom(1000.0, 1.25);
        }
        assert!(v.span.0 >= 10.0 - 1e-3 && v.span.1 <= 24000.0 + 1e-1, "{:?}", v.span);
    }

    #[test]
    fn labels() {
        assert_eq!(hz_text(1000.0, false), "1k");
        assert_eq!(hz_text(2500.0, false), "2.5k");
        assert_eq!(hz_text(50.0, false), "50");
        assert_eq!(hz_text(440.0, true), "440.0 Hz");
        assert_eq!(nice_step(130.0), 200.0);
        assert_eq!(nice_step(0.9), 1.0);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// How long a frame takes to draw at full-width sizes:
    /// `cargo test --release -p specan bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn draw_time() {
        let font = crate::font();
        let source = Source::Voice;
        for (w, h) in [(1280, 400), (1920, 540), (2560, 720), (3840, 1080)] {
            let mut v = View::new(8192, 48000.0, 2, Window::Hann, true);
            let mut c = Canvas::new(w, h);
            v.draw(&mut c, font.as_ref(), "bench", None);
            for (name, wf, tr, sc) in [
                ("all", true, true, true),
                ("no waterfall", false, true, true),
                ("no pitch on it", true, false, true),
                ("no scope", true, true, false),
                ("spectrum only", false, false, false),
            ] {
                (v.show_waterfall, v.pitch_on_waterfall, v.show_scope) = (wf, tr, sc);
                let t0 = Instant::now();
                for i in 0..30 {
                    v.update(&source, 2.0 + i as f64 / 60.0);
                    v.draw(&mut c, font.as_ref(), "bench", None);
                }
                println!("  {w}x{h} {name}: {:.1} ms", (t0.elapsed() / 30).as_secs_f64() * 1e3);
            }
            let t0 = Instant::now();
            for _ in 0..30 {
                v.draw(&mut c, None, "bench", None);
            }
            println!("  {w}x{h} spectrum only, no text: {:.1} ms", (t0.elapsed() / 30).as_secs_f64() * 1e3);
            (v.show_waterfall, v.pitch_on_waterfall, v.show_scope) = (true, true, true);
            for sing in [false, true] {
                v.sing = sing;
                let t0 = Instant::now();
                let mut upd = Duration::ZERO;
                for i in 0..30 {
                    let u = Instant::now();
                    v.update(&source, 2.0 + i as f64 / 60.0);
                    upd += u.elapsed();
                    v.draw(&mut c, font.as_ref(), "bench", None);
                }
                let total = t0.elapsed() / 30;
                println!(
                    "{w}x{h} sing={sing}: {:.1} ms a frame ({:.1} update)",
                    total.as_secs_f64() * 1e3,
                    (upd / 30).as_secs_f64() * 1e3
                );
            }
        }
    }
}
