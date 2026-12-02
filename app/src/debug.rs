//! `--debug`: what the analyser is doing, written to the terminal as text,
//! where termmd flows it beside the pane: a line of numbers a second, and a
//! line for each thing that happens (a note sung, the FFT resized, frames
//! lost).

use std::io::Write;
use std::time::{Duration, Instant};

use specan_dsp::note;

use crate::view::View;

/// Where the pane goes with `--debug` (and no `--place`): fixed, the full
/// width from the second row (the first left to whatever is there, such as
/// a clock), half the height; text scrolls beneath it (`wrap=none`). The
/// log starts on the bottom line, so each line comes in under the pane and
/// rises, under it, out of the top.
pub const PLACE: &str = "fixed=0,1 w=100% h=50% wrap=none";
const EVERY: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct Log {
    start: Instant,
    last: Instant,
    size: usize,
    lost: u64,
    note: Option<f64>,
}

impl Log {
    pub fn new(view: &View) -> Log {
        let now = Instant::now();
        // To the bottom line (cursor down, as far as it goes): the log rises
        // from there.
        print!("\x1b[999B\r");
        println!("specan --debug: a status line a second; notes, FFT sizes and losses as they happen");
        Log { start: now, last: now, size: view.analyser.size(), lost: 0, note: None }
    }

    /// After a frame: the lines there are to write.
    pub fn frame(&mut self, view: &View) {
        let t = self.start.elapsed().as_secs_f32();
        let mut out = std::io::stdout().lock();
        let feed = &view.feed;
        let size = view.analyser.size();
        if size != self.size {
            let why = if view.auto_size { format!(" (auto, load {:.1}%)", total_load(view)) } else { String::new() };
            let _ = writeln!(out, "{t:7.1}s  FFT {} → {size}{why}", self.size);
            self.size = size;
        }
        if feed.lost > self.lost {
            let n = feed.lost - self.lost;
            let ms = n as f32 * 1000.0 / view.analyser.rate();
            let _ = writeln!(out, "{t:7.1}s  LOST {n} frames ({ms:.0} ms), {} in all", feed.lost);
            self.lost = feed.lost;
        }
        if let Some(s) = view.voice.notes.back().filter(|s| Some(s.start) != self.note) {
            self.note = Some(s.start);
            let _ = writeln!(
                out,
                "{t:7.1}s  note {:4} {:+4.0}¢ ±{:<3.0} {:.2} s",
                note::name(s.midi),
                s.mean,
                s.spread,
                s.end - s.start
            );
        }
        if self.last.elapsed() >= EVERY {
            self.last = Instant::now();
            let fps = view.fps.map_or("—".into(), |f| format!("{f:.0}"));
            let input = feed.input_rate.map_or("—".into(), |r| format!("{:.1}k", r / 1000.0));
            let backlog = feed.backlog as f32 * 1000.0 / view.analyser.rate();
            let voice = match (view.voice.now(), view.voice.latest) {
                (Some((hz, n)), Some(p)) => {
                    format!("{} {:+.0}¢ {hz:.1} Hz c{:.2}", n.name(), n.cents, p.clarity)
                }
                (_, Some(p)) => format!("— {:.0} dB", p.level_db),
                _ => "—".into(),
            };
            let _ = writeln!(
                out,
                "{t:7.1}s  {fps} fps  in {input}  FFT {size}  load {:.1}%  backlog {backlog:.0} ms  lost {}  voice {voice}",
                total_load(view),
                feed.lost,
            );
        }
        let _ = out.flush();
    }
}

fn total_load(view: &View) -> f32 {
    (view.feed.load + view.feed.pitch_load) * 100.0
}
