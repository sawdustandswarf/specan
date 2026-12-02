//! The analyser in a pane of termmd: a surface placed in the terminal's
//! output, a frame drawn whenever termmd will take one (the spectrum moves
//! all the time), input from the terminal.

use std::rc::Rc;
use std::time::Duration;

use termmd_surface::{Connection, Decoder, Event, InputModes, Request};
use termmd_vulkan::dmabuf::{self, ARGB8888};
use termmd_vulkan::ffi::{VK_IMAGE_USAGE_SAMPLED_BIT, VK_IMAGE_USAGE_TRANSFER_DST_BIT};
use view2dplus_vector::{Canvas, Font};

use crate::Result;
use crate::gpu::{self, Slot, Staging};
use crate::source::{Clock, Source};
use crate::view::{Step, View};

/// Where it goes without `--place`: the full width, rows of its own (the
/// shell's text goes on below), half the screen's height.
pub const DEFAULT_PLACE: &str = "place=full w=100% h=50%";
/// Where `--idle` puts it: small, over the top right corner.
pub const IDLE_PLACE: &str = "fixed=top-right w=48 h=12";
const FIRST_SIZE: (u32, u32) = (800, 400);
/// Buffers termmd shows in turn: one shown, one waiting to be, one drawn
/// into.
const BUFFERS: u32 = 3;
/// Frames at most this often (120 a second), whatever the display's rate;
/// termmd's frame events pace it to the display below that.
const FRAME_EVERY: Duration = Duration::from_millis(8);

/// Show `view` of `source` in termmd, placed by `place`'s keys, until it
/// quits or termmd goes.
pub fn show(
    mut view: View,
    source: Source,
    clock: Clock,
    font: Option<Font>,
    place: &str,
    focus: bool,
    debug: bool,
) -> Result<()> {
    let mut conn = Connection::from_env().map_err(|e| format!("not in termmd ({e}); --png OUT.png draws a picture"))?;
    let surface = conn.create(FIRST_SIZE.0, FIRST_SIZE.1, focus)?.surface;
    termmd_surface::place(surface, place)?;
    // After placing, so its first line already flows beside the pane.
    let mut log = debug.then(|| crate::debug::Log::new(&view));
    conn.send(&Request::Modes { surface, modes: InputModes::app() }, None)?;
    let mut decoder = Decoder::new();

    let device = Rc::new(termmd_vulkan::open_default(None)?);
    let usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    let mods = dmabuf::modifiers(&device, ARGB8888, usage | VK_IMAGE_USAGE_SAMPLED_BIT)?;
    let mut slots: Vec<Slot> = Vec::new();
    let mut staging: Option<Staging> = None;
    let mut canvas = Canvas::new(1, 1);
    let mut size = (0, 0);
    let mut in_flight = false;
    let mut last_frame = std::time::Instant::now() - FRAME_EVERY;
    let name = source.name();
    // Frames shown, counted a second at a time.
    let (mut shown, mut counting) = (0u32, std::time::Instant::now());

    // A frame drawn ahead, waiting for termmd to want one: drawing the next
    // while the last is on screen means a frame that takes most of a vsync
    // to draw doesn't make every other one late.
    let mut drawn: Option<usize> = None;
    loop {
        let ready = drawn.is_none() && size != (0, 0) && slots.iter().any(|s| !s.busy);
        let wait = FRAME_EVERY.saturating_sub(last_frame.elapsed());
        let timeout = if ready { wait } else { Duration::from_millis(100) };
        let ev = match conn.next(Some(timeout)) {
            Ok(ev) => ev,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if let Some(ev) = ev {
            match ev {
                Event::Configure { width, height, .. } if (width, height) != size && width > 0 && height > 0 => {
                    for b in 0..slots.len() as u32 {
                        conn.send(&Request::Forget { surface, buffer: b }, None)?;
                    }
                    slots = (0..BUFFERS)
                        .map(|b| Slot::new(&device, &conn, surface, b, (width, height), &mods))
                        .collect::<Result<_>>()?;
                    staging = Some(Staging::new(&device, width as u64 * height as u64 * 4)?);
                    canvas = Canvas::new(width, height);
                    size = (width, height);
                    in_flight = false;
                    drawn = None;
                }
                Event::Frame { .. } => {
                    in_flight = false;
                    // The one drawn ahead goes at once.
                    if let Some(b) = drawn.take() {
                        conn.send(&Request::Present { surface, buffer: b as u32 }, None)?;
                        in_flight = true;
                    }
                    shown += 1;
                    let secs = counting.elapsed().as_secs_f32();
                    if secs >= 1.0 {
                        view.fps = Some(shown as f32 / secs);
                        (shown, counting) = (0, std::time::Instant::now());
                    }
                }
                Event::Release { buffer, .. } => {
                    if let Some(s) = slots.get_mut(buffer as usize) {
                        s.busy = false;
                    }
                }
                Event::Input { data, .. } => {
                    for input in decoder.feed(&data) {
                        if view.input(&input) == Step::Quit {
                            conn.send(&Request::Destroy { surface }, None)?;
                            return Ok(());
                        }
                    }
                }
                Event::Error { message } => eprintln!("specan: termmd says: {message}"),
                _ => {}
            }
            continue;
        }
        if !ready || last_frame.elapsed() < FRAME_EVERY {
            continue;
        }
        last_frame = std::time::Instant::now();
        let b = slots.iter().position(|s| !s.busy).expect("ready: one is free");
        view.update(&source, clock.now());
        let error = source.error();
        view.draw(&mut canvas, font.as_ref(), &name, error.as_deref());
        if let Some(log) = log.as_mut() {
            log.frame(&view);
        }
        let staging = staging.as_mut().expect("made with the slots");
        staging.pixels(size).copy_from_slice(&canvas.pixels);
        gpu::copy(&device, staging, &slots[b].image, size)?;
        slots[b].busy = true;
        if in_flight {
            // termmd is still showing the last: this one goes on its Frame.
            drawn = Some(b);
        } else {
            conn.send(&Request::Present { surface, buffer: b as u32 }, None)?;
            in_flight = true;
        }
    }
}
