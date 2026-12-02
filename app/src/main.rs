//! `specan`: a spectrum analyser in a pane of termmd, drawn as vector
//! graphics.
//!
//! `specan [--source monitor|mic|NAME] [--file F.wav] [--demo]` shows the
//! spectrum of what is playing (by default), a microphone, a WAV file or a
//! demo signal; `--png OUT.png` draws a picture instead; `--list` lists
//! the sources there are.

mod debug;
mod feed;
mod gpu;
mod scope;
mod show;
mod source;
mod view;
mod voice;
mod waterfall;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use scope::Trigger;
use source::{Clock, Source};
use specan_dsp::Window;
use view::View;
use view2dplus_vector::{Canvas, Font};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Printed when specan starts, and alone by `--version`.
const BANNER: &str =
    concat!("specan v", env!("CARGO_PKG_VERSION"), "\nCopyright © 2026\nRichard Binet\nsawdust and swarf");

const USAGE: &str = "\
usage: specan [--source monitor|mic|NAME | --file F.wav | --demo [voice]]
              [--place KEYS] [--focus=no] [--idle] [--fft auto|N] [--window NAME]
              [--linear] [--trigger auto|normal|off] [--sing] [--a4 HZ] [--debug]
       specan ... --png OUT.png [--size WxH] [--after SECONDS] [--at SECONDS]
       specan --list
       specan --version

The spectrum of what is playing (--source monitor, the default), the default
microphone (mic), a source by name (--list), a WAV file (played silently,
looping) or a demo signal, in a pane of termmd, with the waveform under it.
Every sample is analysed; the monitor line shows frames a second, the rate
sound comes in at, the backlog, the analysis load and frames lost.

Keys: space freezes, w the window, [ ] a fixed FFT size, s auto size, a the
averaging, h held peaks (r resets them and the waterfall), c the channel, l log/linear, f the
full span, up/down the top of the scale, + - the dB range, g the waterfall, t the time plot
(, . its sweep, v its gain: auto or fixed, m its trigger), n the pitch on the waterfall,
p the singing view, ? all of them, q quits. The wheel
zooms the frequency axis (over the time plot, its sweep) and a drag pans it;
the pointer reads out.

--fft: auto (the default: as large as the CPU analyses every sample easily,
  up to 65536) or a power of two from 1024 to 65536.
--window: hann, blackman-harris, flat-top or rectangular.
--trigger: the time plot's. auto (the default) triggers on a rising edge when
  there is one and runs free when there isn't; normal holds the last
  triggered sweep until the next; off always runs free.
--sing: start in the singing view (p): a tuner, the score and the pitch
  trail. The voice is followed always: its note on the spectrum, and a
  readout under the source's name. In tune means within 10 cents of the
  nearest semitone; --a4 sets A4 (440).
--debug: write what it is doing to the terminal: a line a second (fps, input
  rate, FFT size, load, backlog, lost, voice) and a line for each note sung,
  FFT resize and loss. The pane goes fixed, full width from the second row,
  half the height (\"fixed=0,1 w=100% h=50% wrap=none\"); the log starts on
  the bottom line and scrolls up beneath it. Beside it instead:
  --place 'fixed=top-right w=50% h=100% wrap=left'.
--demo voice: a made-up singer, some notes off pitch.
--png: one picture after --after seconds of sound (1), and the monitor's
  numbers; --at: so far into a file or the demo.
--place: termmd placement keys (default \"place=full w=100% h=50%\": the
  full width; \"place=right w=50% h=50%\" puts it beside the shell).
SPECAN_FONT: the font for labels.";

#[derive(Debug, PartialEq)]
enum From {
    Live(String),
    File(PathBuf),
    Demo,
    Voice,
}

#[derive(Debug)]
struct Options {
    from: From,
    list: bool,
    png: Option<PathBuf>,
    size: (u32, u32),
    at: f64,
    /// Seconds of frames before `--png` draws.
    after: f64,
    place: String,
    focus: bool,
    /// The FFT's size: fixed, or `None` for auto.
    fft: Option<usize>,
    window: Window,
    log: bool,
    trigger: Trigger,
    /// A4's frequency, for the voice's notes.
    a4: f32,
    /// Start in the singing view.
    sing: bool,
    /// Write what it is doing to the terminal, beside the pane.
    debug: bool,
}

fn options(args: impl Iterator<Item = String>) -> Result<Options> {
    let mut o = Options {
        from: From::Live("monitor".into()),
        list: false,
        png: None,
        size: (1000, 500),
        at: 2.0,
        after: 1.0,
        place: String::new(),
        focus: true,
        fft: None,
        window: Window::Hann,
        log: true,
        trigger: Trigger::Auto,
        a4: 440.0,
        sing: false,
        debug: false,
    };
    let (mut place, mut focus, mut idle, mut chosen) = (None, None, false, 0);
    let mut args = args
        .flat_map(|a| match a.split_once('=') {
            Some((k, v)) if a.starts_with("--") => vec![k.to_string(), v.to_string()],
            _ => vec![a],
        })
        .peekable();
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--source" => {
                o.from = From::Live(value("--source")?);
                chosen += 1;
            }
            "--file" => {
                o.from = From::File(PathBuf::from(value("--file")?));
                chosen += 1;
            }
            "--demo" => {
                o.from = From::Demo;
                if args.peek().is_some_and(|a| a == "voice") {
                    args.next();
                    o.from = From::Voice;
                }
                chosen += 1;
            }
            "--a4" => {
                let v = value("--a4")?;
                o.a4 = v
                    .parse::<f32>()
                    .ok()
                    .filter(|a| (400.0..=480.0).contains(a))
                    .ok_or(format!("--a4 {v}: 400 to 480 Hz"))?;
            }
            "--sing" => o.sing = true,
            "--debug" => o.debug = true,
            "--list" => o.list = true,
            "--png" => o.png = Some(PathBuf::from(value("--png")?)),
            "--size" => {
                let v = value("--size")?;
                let (w, h) = v.split_once('x').ok_or("--size is WxH")?;
                o.size = (w.parse()?, h.parse()?);
                if o.size.0 < 16 || o.size.1 < 16 || o.size.0 > 8192 || o.size.1 > 8192 {
                    return Err("--size: 16 to 8192 a side".into());
                }
            }
            "--after" => {
                o.after = value("--after")?.parse::<f64>().map_err(|e| format!("--after: {e}"))?.clamp(0.1, 600.0)
            }
            "--at" => o.at = value("--at")?.parse::<f64>().map_err(|e| format!("--at: {e}"))?.max(0.0),
            "--fft" => {
                let v = value("--fft")?;
                o.fft = match v.as_str() {
                    "auto" => None,
                    v => match v.parse::<usize>() {
                        Ok(n) if (1024..=65536).contains(&n) && n.is_power_of_two() => Some(n),
                        _ => return Err(format!("--fft {v}: auto, or a power of two from 1024 to 65536").into()),
                    },
                };
            }
            "--window" => {
                o.window = match value("--window")?.to_ascii_lowercase().as_str() {
                    "hann" => Window::Hann,
                    "blackman-harris" | "bh" => Window::BlackmanHarris,
                    "flat-top" | "flattop" => Window::FlatTop,
                    "rectangular" | "rect" | "none" => Window::Rectangular,
                    w => return Err(format!("--window {w}: hann, blackman-harris, flat-top or rectangular").into()),
                }
            }
            "--linear" => o.log = false,
            "--trigger" => {
                let v = value("--trigger")?;
                o.trigger = Trigger::parse(&v).ok_or(format!("--trigger {v}: auto, normal or off"))?;
            }
            "--place" => place = Some(value("--place")?),
            "--idle" => idle = true,
            "--focus" => {
                focus = Some(match value("--focus")?.as_str() {
                    "yes" => true,
                    "no" => false,
                    v => return Err(format!("--focus={v}: yes or no").into()),
                })
            }
            "-h" | "--help" => return Err(USAGE.into()),
            s => return Err(format!("unknown argument {s}\n{USAGE}").into()),
        }
    }
    if chosen > 1 {
        return Err("one of --source, --file and --demo".into());
    }
    o.place = place.unwrap_or_else(|| {
        if idle {
            show::IDLE_PLACE
        } else if o.debug {
            debug::PLACE
        } else {
            show::DEFAULT_PLACE
        }
        .to_string()
    });
    o.focus = focus.unwrap_or(!idle);
    Ok(o)
}

/// Fonts for the labels, the first there is: `$SPECAN_FONT`, then common ones.
fn font() -> Option<Font> {
    let mut paths: Vec<PathBuf> = std::env::var_os("SPECAN_FONT").map(PathBuf::from).into_iter().collect();
    paths.extend(
        [
            "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf",
        ]
        .map(PathBuf::from),
    );
    let f = Font::first_of(&paths);
    if f.is_none() {
        eprintln!("specan: no font found (SPECAN_FONT names one); no labels");
    }
    f
}

fn list() -> Result<()> {
    let mut c = audio::Client::connect("specan")?;
    let info = c.server_info()?;
    println!("{}", info.name);
    for d in c.sources()? {
        let default = if Some(&d.name) == info.default_source.as_ref() { "  (mic: the default)" } else { "" };
        let monitor = match &d.monitor {
            Some(s) if Some(s) == info.default_sink.as_ref() => "  (monitor: the default sink's)",
            _ => "",
        };
        println!("{}\n    {}{default}{monitor}", d.name, d.description);
    }
    Ok(())
}

fn run(o: Options) -> Result<()> {
    if o.list {
        return list();
    }
    let source = match &o.from {
        From::Live(name) => Source::live(name)?,
        From::File(path) => Source::file(path)?,
        From::Demo => Source::Demo,
        From::Voice => Source::Voice,
    };
    let rate = source.spec().rate as f32;
    let channels = source.spec().channels as usize;
    let mut view = View::new(o.fft.unwrap_or(4096), rate, channels, o.window, o.log);
    view.auto_size = o.fft.is_none();
    view.scope.trigger = o.trigger;
    view.voice.a4 = o.a4;
    view.sing = o.sing;
    let font = font();
    let Some(out) = o.png else {
        let clock = Clock::new(0.0);
        return show::show(view, source, clock, font, &o.place, o.focus, o.debug);
    };
    // Frames for a while in real time, as on screen, so the averages, held
    // peaks and (in auto) the FFT size are what they would be there.
    // Laid out first, so the waterfall has an axis to put rows on.
    let mut canvas = Canvas::new(o.size.0, o.size.1);
    view.draw(&mut canvas, font.as_ref(), &source.name(), None);
    let clock = Clock::new((o.at - o.after).max(0.0));
    let frames = (o.after * 30.0).ceil() as usize;
    for _ in 0..=frames {
        std::thread::sleep(Duration::from_millis(33));
        view.update(&source, clock.now());
    }
    view.draw(&mut canvas, font.as_ref(), &source.name(), source.error().as_deref());
    std::fs::write(&out, view2dplus_vector::png::encode(&canvas)).map_err(|e| format!("{}: {e}", out.display()))?;
    if let Some(p) = view.analyser.peak(20.0) {
        eprintln!("peak {:.1} Hz at {:.1} dBFS", p.hz, p.db);
    }
    let feed = &view.feed;
    eprintln!(
        "FFT {}{}, load {:.2}%, backlog {} frames, lost {} frames, in {}",
        view.analyser.size(),
        if view.auto_size { " (auto)" } else { "" },
        feed.load * 100.0,
        feed.backlog,
        feed.lost,
        feed.input_rate.map_or("—".into(), |r| format!("{r:.0} frames/s")),
    );
    let v = &view.voice;
    if v.session.points > 0 || v.now().is_some() {
        eprintln!("{}", v.readout());
        let notes: Vec<String> = v
            .notes
            .iter()
            .map(|s| format!("{} {:+.0}¢ ±{:.0}", specan_dsp::note::name(s.midi), s.mean, s.spread))
            .collect();
        eprintln!("notes: {}", notes.join(", "));
    }
    Ok(())
}

fn main() -> ExitCode {
    println!("{BANNER}");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-v" || a == "--version") {
        return ExitCode::SUCCESS;
    }
    match options(args.into_iter()).and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("specan: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(a: &[&str]) -> Result<Options> {
        options(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn arguments() {
        let o = opts(&[]).unwrap();
        assert_eq!(
            (o.from, o.place.as_str(), o.focus, o.fft),
            (From::Live("monitor".into()), show::DEFAULT_PLACE, true, None)
        );
        let o = opts(&["--demo", "--png", "a.png", "--size=640x320", "--fft", "4096", "--window", "flat-top"]).unwrap();
        assert_eq!((o.from, o.size, o.fft, o.window), (From::Demo, (640, 320), Some(4096), Window::FlatTop));
        assert_eq!(opts(&["--fft", "65536"]).unwrap().fft, Some(65536));
        assert_eq!(opts(&["--fft=auto"]).unwrap().fft, None);
        let o = opts(&["--source=mic", "--idle", "--linear"]).unwrap();
        assert_eq!(
            (o.from, o.place.as_str(), o.focus, o.log),
            (From::Live("mic".into()), show::IDLE_PLACE, false, false)
        );
        assert!(opts(&["--demo", "--file", "x.wav"]).is_err());
        assert!(opts(&["--fft", "1000"]).is_err());
        assert!(opts(&["--window", "kaiser"]).is_err());
        assert_eq!(opts(&["--trigger=normal"]).unwrap().trigger, Trigger::Normal);
        assert_eq!(opts(&[]).unwrap().trigger, Trigger::Auto);
        assert!(opts(&["--trigger", "sometimes"]).is_err());
        assert!(opts(&["stray"]).is_err());
    }
}
