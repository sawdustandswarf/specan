//! The waterfall: the spectrum's history, a row every 50 ms of sound, the
//! newest at the top, each level a colour. A row is the loudest each bin
//! was over its 50 ms (so a click between two rows still shows), kept as
//! one level per pixel column of the axis it was made on, with that axis:
//! zoomed or panned since, it is mapped to the axis now by frequency.
//!
//! It is the one picture in specan that is pixels rather than paths: a
//! spectrogram is an image, a level per cell, so it is written straight
//! into the canvas; the labels and the readout over it are paths as
//! everything else.

use std::collections::VecDeque;

use view2dplus_vector::{Align, Canvas, Font, Path, Pt, Rect};

use crate::view::{hz_text, ink, tag};

/// Seconds of sound a row stands for.
pub const ROW_SECONDS: f32 = 0.05;
/// Rows kept: more than any pane is tall.
const MAX_ROWS: usize = 2048;
/// Rows that wait to be placed at most (each is a whole spectrum).
const MAX_WAITING: usize = 64;

/// A frequency axis across pixel columns, as the spectrum's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub lo: f32,
    pub hi: f32,
    pub log: bool,
    /// The plot's left and width, pixels.
    pub x: f32,
    pub w: f32,
}

impl Axis {
    pub fn hz(&self, px: f32) -> f32 {
        let t = (px - self.x) / self.w;
        if self.log { self.lo * (self.hi / self.lo).powf(t) } else { self.lo + t * (self.hi - self.lo) }
    }

    pub fn px(&self, hz: f32) -> f32 {
        let t = if self.log {
            (hz.max(1e-3) / self.lo).ln() / (self.hi / self.lo).ln()
        } else {
            (hz - self.lo) / (self.hi - self.lo)
        };
        self.x + t * self.w
    }

    /// The first whole pixel column, and how many there are.
    pub fn columns(&self) -> (i64, usize) {
        let x0 = self.x.ceil() as i64;
        (x0, ((self.x + self.w).floor() as i64 - x0).max(0) as usize)
    }
}

#[derive(Debug)]
struct Row {
    axis: Axis,
    /// Seconds of sound at the middle of its newest block.
    t: f64,
    /// dBFS per pixel column from the axis' first.
    db: Vec<f32>,
}

#[derive(Debug)]
pub struct Waterfall {
    /// Newest first.
    rows: VecDeque<Row>,
    /// The loudest each bin has been in the row being gathered, and for how
    /// long it has gathered.
    gathering: Vec<f32>,
    gathered: f32,
    /// Rows gathered, as their time and bins, waiting to be made columns.
    ready: Vec<(f64, Vec<f32>)>,
    /// Where it was drawn last, for the mouse.
    pub rect: Option<Rect>,
    palette: [[u8; 4]; 256],
}

impl Waterfall {
    pub fn new() -> Waterfall {
        Waterfall {
            rows: VecDeque::new(),
            gathering: Vec::new(),
            gathered: 0.0,
            ready: Vec::new(),
            rect: None,
            palette: palette(),
        }
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.gathering.clear();
        self.gathered = 0.0;
        self.ready.clear();
    }

    /// One analysed block's spectrum (per bin), `dt` seconds of sound on,
    /// its middle `t` seconds into the sound.
    pub fn gather(&mut self, spectrum: &[f32], dt: f32, t: f64) {
        if self.gathering.len() != spectrum.len() {
            // A new FFT size: start the row again.
            self.gathering.clear();
            self.gathering.resize(spectrum.len(), f32::NEG_INFINITY);
            self.gathered = 0.0;
        }
        for (g, &s) in self.gathering.iter_mut().zip(spectrum) {
            *g = g.max(s);
        }
        self.gathered += dt;
        if self.gathered >= ROW_SECONDS {
            self.gathered -= ROW_SECONDS;
            let row = std::mem::replace(&mut self.gathering, vec![f32::NEG_INFINITY; spectrum.len()]);
            self.ready.push((t, row));
            // Not taken (nothing drawn yet to place them on): only the newest wait.
            if self.ready.len() > MAX_WAITING {
                self.ready.remove(0);
            }
        }
    }

    /// The rows gathered since last asked, as their time and bins, oldest
    /// first.
    pub fn take_ready(&mut self) -> Vec<(f64, Vec<f32>)> {
        std::mem::take(&mut self.ready)
    }

    /// A finished row: `db` per pixel column of `axis`, of time `t`.
    pub fn push(&mut self, axis: Axis, db: Vec<f32>, t: f64) {
        self.rows.push_front(Row { axis, t, db });
        self.rows.truncate(MAX_ROWS);
    }

    /// The top row's time, seconds of sound.
    pub fn newest(&self) -> Option<f64> {
        self.rows.front().map(|r| r.t)
    }

    /// Draw the rows in `r` on `axis` (the spectrum's now), coloured from
    /// `floor` dBFS (dark) to `top` (bright); time down the left; the
    /// pointer's readout.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        font: Option<&Font>,
        fs: f32,
        r: Rect,
        axis: Axis,
        (floor, top): (f32, f32),
        pointer: Option<Pt>,
    ) {
        self.rect = Some(r);
        let mut bg = Path::new();
        bg.rounded_rect(r.inset(-1.0), 4.0);
        c.fill(&bg, ink::plot());

        let (x0, cols) = axis.columns();
        let y0 = r.y.ceil() as usize;
        let y1 = (r.bottom().floor() as usize).min(c.height as usize);
        let width = c.width as usize;
        let scale = 255.0 / (top - floor).max(1e-3);
        // Where each column of the axis now is in a row of another: worked
        // out again only when the rows' axis changes.
        let mut map: Vec<Option<usize>> = Vec::new();
        let mut mapped: Option<Axis> = None;
        for (k, y) in (y0..y1).enumerate() {
            let Some(row) = self.rows.get(k) else { break };
            if mapped != Some(row.axis) {
                map = mapping(&axis, &row.axis, row.db.len());
                mapped = Some(row.axis);
            }
            let line = &mut c.pixels[y * width * 4..(y + 1) * width * 4];
            for (i, m) in map.iter().enumerate().take(cols) {
                let x = x0 + i as i64;
                let Some(j) = m else { continue };
                if x < 0 || x as usize >= width {
                    continue;
                }
                let level = ((row.db[*j] - floor) * scale).clamp(0.0, 255.0) as usize;
                let x = x as usize * 4;
                line[x..x + 4].copy_from_slice(&self.palette[level]);
            }
        }

        let Some(f) = font else { return };
        // Time down the left: a label every few seconds.
        let rows_per_s = 1.0 / ROW_SECONDS;
        let step =
            [1.0f32, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0].into_iter().find(|s| s * rows_per_s >= fs * 2.5).unwrap_or(60.0);
        let mut t = 0.0;
        while (t * rows_per_s) < r.h - fs * 0.5 {
            let y = r.y + t * rows_per_s;
            c.line(Pt::new(r.x - fs * 0.3, y), Pt::new(r.x, y), 1.0, ink::label());
            let text = format!("{t:.0} s");
            let at = Pt::new(r.x - fs * 0.5, (y + f.cap_height(fs * 0.85) / 2.0).max(r.y + f.cap_height(fs * 0.85)));
            c.text(f, &text, fs * 0.85, at, Align::Right, ink::label());
            t += step;
        }
        if let Some(p) = pointer.filter(|p| r.contains(*p)) {
            let k = (p.y - y0 as f32).max(0.0) as usize;
            let hz = axis.hz(p.x);
            let level = self.rows.get(k).and_then(|row| {
                let j = (row.axis.px(hz) - row.axis.columns().0 as f32).floor();
                (j >= 0.0).then(|| row.db.get(j as usize).copied()).flatten()
            });
            let ago = k as f32 * ROW_SECONDS;
            let text = match level {
                Some(db) => format!("{}  {db:.1} dB  {ago:.2} s ago", hz_text(hz, true)),
                None => format!("{}  {ago:.2} s ago", hz_text(hz, true)),
            };
            c.line(Pt::new(p.x, r.y), Pt::new(p.x, r.bottom()), 1.0, ink::text().alpha(0.35));
            tag(c, f, &text, fs, Pt::new(p.x, r.bottom() - fs * 0.6), r);
        }
    }
}

/// For each column of `now`, the column of a row on `then` (of `len`
/// columns) at the same frequency, if it has one.
fn mapping(now: &Axis, then: &Axis, len: usize) -> Vec<Option<usize>> {
    let (x0, cols) = now.columns();
    if now == then {
        return (0..cols).map(|i| (i < len).then_some(i)).collect();
    }
    let (t0, _) = then.columns();
    (0..cols)
        .map(|i| {
            let hz = now.hz(x0 as f32 + i as f32 + 0.5);
            let j = (then.px(hz) - t0 as f32).floor();
            (j >= 0.0 && (j as usize) < len).then_some(j as usize)
        })
        .collect()
}

/// Dark to bright through purple, red, orange and pale yellow (as
/// matplotlib's inferno), from the plot's own background; BGRA.
fn palette() -> [[u8; 4]; 256] {
    const STOPS: [(f32, u32); 6] =
        [(0.0, 0x11161f), (0.15, 0x1b0c41), (0.4, 0x6a176e), (0.6, 0xbc3754), (0.8, 0xf98e09), (1.0, 0xfcffa4)];
    let mut out = [[0u8; 4]; 256];
    for (i, px) in out.iter_mut().enumerate() {
        let t = i as f32 / 255.0;
        let k = STOPS.windows(2).position(|w| t <= w[1].0).unwrap_or(STOPS.len() - 2);
        let ((t0, a), (t1, b)) = (STOPS[k], STOPS[k + 1]);
        let u = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
        let ch = |s: u32| {
            let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
            (x + (y - x) * u).round() as u8
        };
        *px = [ch(0), ch(8), ch(16), 255];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(lo: f32, hi: f32) -> Axis {
        Axis { lo, hi, log: true, x: 10.0, w: 100.0 }
    }

    #[test]
    fn gathers_rows_by_sound_time() {
        let mut w = Waterfall::new();
        w.gather(&[-50.0, -10.0], 0.03, 1.0);
        assert!(w.take_ready().is_empty());
        w.gather(&[-20.0, -40.0], 0.03, 1.03);
        assert_eq!(w.take_ready(), [(1.03, vec![-20.0, -10.0])], "the loudest of each bin over 50 ms");
        // A new size starts the row again.
        w.gather(&[-1.0, -2.0, -3.0], 0.06, 1.09);
        assert_eq!(w.take_ready(), [(1.09, vec![-1.0, -2.0, -3.0])]);
    }

    #[test]
    fn rows_follow_the_axis() {
        let a = axis(20.0, 20000.0);
        assert!((a.hz(a.px(1000.0)) - 1000.0).abs() < 0.1);
        assert_eq!(mapping(&a, &a, 100).iter().flatten().count(), 100);
        // Zoomed in to 100 Hz - 10 kHz: every column still has one in the row.
        let z = axis(100.0, 10000.0);
        let m = mapping(&z, &a, 100);
        assert!(m.iter().all(|j| j.is_some()));
        // The middle of the new axis (1 kHz) is where 1 kHz was.
        let j = m[50].unwrap() as f32 + 10.0;
        assert!((a.hz(j) - 1000.0).abs() / 1000.0 < 0.05, "{}", a.hz(j));
        // Zoomed out past what the row had: no columns there.
        let out = axis(10.0, 24000.0);
        assert!(mapping(&out, &a, 100)[0].is_none());
    }

    #[test]
    fn draws_newest_at_the_top() {
        let mut w = Waterfall::new();
        let a = Axis { lo: 20.0, hi: 20000.0, log: true, x: 0.0, w: 10.0 };
        w.push(a, vec![-100.0; 10], 1.0);
        w.push(a, vec![0.0; 10], 1.05); // newest: loud
        assert_eq!(w.newest(), Some(1.05));
        let mut c = Canvas::new(10, 4);
        w.draw(&mut c, None, 12.0, Rect::new(0.0, 0.0, 10.0, 4.0), a, (-100.0, 0.0), None);
        assert_eq!(c.rgb_at(5, 0), 0xfcffa4, "top row: the loudest colour");
        assert_eq!(c.rgb_at(5, 1), 0x11161f, "the row under: the floor's");
        assert_eq!(palette()[0], [0x1f, 0x16, 0x11, 255]);
    }
}
