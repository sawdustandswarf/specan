# specan — Implementation plan

Status: `[x]` done · `[~]` in progress · `[ ]` not started.
How it works is in [DESIGN.md](DESIGN.md).

## M1 — A spectrum on screen

Goal: `specan &` beside the shell shows the spectrum of what is playing, live.

- [x] 1.1 `audio` (its own repository): PulseAudio's native protocol, std only: connect,
  authorise, server info, sources and sinks, record and playback streams of float
  samples; a `Tap` that records in a thread into a ring; WAV read and write;
  examples `devices`, `meter`, `tone`
  - Checked against PipeWire 1.6.9's `pipewire-pulse` (protocol 32 agreed): a
    tone played at 0.02 reads -34 dB on the speaker's monitor
- [x] 1.2 Workspace (`vector`, `dsp`, `app`), docs, zero third-party crates
- [x] 1.3 `specan-vector`: paths (lines, quadratics, cubics, rects, rounded
  rects, circles), the signed-area rasterizer, non-zero and even-odd, clipping,
  solid and linear gradient paint, strokes with round joins and butt, round or
  square caps, text from termmd-font outlines, PNG through termmd-deflate
- [x] 1.4 `specan-dsp`: the FFT checked against the definition; Hann,
  Blackman-Harris, flat top, rectangular; the Analyser: dBFS, averaging by time
  constant, held peaks, the peak between bins
- [x] 1.5 The view: log or linear axis, a grid of decades and 1-2-5 steps,
  labels only where they fit, the trace shaded to the floor, held peaks, the
  peak marked, the pointer's readout, a status line, a key list (`?`)
- [x] 1.6 In termmd: placed by `--place` (`--idle`: small, top right), `--focus`;
  a frame each time termmd takes one, at most every 16 ms. Checked in termmd's
  headless host (`--surfaces`): placed, keys reach it, `q` quits; live monitor
- [x] 1.7 Sources: `--source monitor|mic|NAME`, `--file`, `--demo`; `--list`;
  `--png` after a second of frames (`--at` for files and the demo)

## M2 — Next

- [x] 2.0 The time plot under the spectrum: `t` shows it, `,` `.` (or the wheel
  over it) the sweep from 1 to 500 ms, `v` its gain; a rising-edge trigger,
  free-running without one; a line or a min-max band by samples per column; the
  pointer reads time and level
  - The trigger looks back a sweep or 50 ms, whichever is longer: a sweep's worth
    alone missed the period of a 440 Hz tone at a 1 ms sweep
  - Trigger modes as a scope's: auto (an edge if there is one, else free), normal
    (only an edge; the last triggered sweep held, "waiting"), off; `m` cycles them,
    `--trigger` sets one
  - Silence (digital zeros from an idle monitor) lies on the spectrum's floor with
    a note saying so, instead of falling off the plot
- [x] 2.1a Every sample analysed: frames taken by number from the tap, blocks a
  hop apart from a cursor (half the FFT, at most 50 ms); averaging and peak fall in
  sound time. The monitor line: fps, input rate, backlog, load, lost. Auto FFT
  size from 1024 to 65536 by load and backlog; `[` `]` fix it, `s` restores auto
  - `audio::Tap::read(from, n)` with `Gap::Gone`/`NotYet`; the ring is 4 s
  - Live, 10 s of a 3 kHz tone from the speaker monitor (`--png --after 10`): auto
    reached 65536 at 6.6% load, no backlog, nothing lost, 48.1 kHz in
- [x] 2.3a The time plot autoscales: 1-2-5 gains to ×1000, down at once, up after
  a second small; `v` cycles auto and fixed gains. Live, a 0.02 tone settles at ×20
- [ ] 2.1 Check it in a real termmd window: the frame rate at full screen, the
  pointer readout, drag and wheel
- [x] 2.2 A waterfall under the spectrum, on its axis: a row each 50 ms (the
  loudest of each bin over it), coloured over the dB scale, remapped by frequency
  on zoom and pan; `g` shows it, `r` clears it; time down the left; the pointer
  reads frequency, level and age
  - Rows wait (at most 64) until the first draw gives them an axis; `--png` lays
    the pane out before it starts, so its waterfall fills too
- [x] 2.7 Follow a singer: McLeod pitch (2048-frame windows every 10 ms, on a
  cursor of its own), notes (a semitone held 100 ms), the error in cents from
  the nearest semitone (`--a4`); on the spectrum, a readout, the pitch over the waterfall (`n`)
  and a singing view (`p`, `--sing`) with a tuner and a score; `--demo voice`
  - Tests: sines and weak-fundamental tones within a cent, no octave errors;
    noise and silence unvoiced; the demo voice's eight notes read back within
    2¢ of how they are sung; live, a 446 Hz tone reads A4 +23¢
  - Found on the way: when auto grew the FFT the spectrum went blank until a
    whole larger block came; the history now keeps 65536 frames and a resize
    starts from the newest block
- [ ] 2.8 Accuracy against a key and scale (the nearest note of the scale)
- [ ] 2.9 Against a target melody (later; no MIDI here)
- [ ] 2.3 Octave and third-octave smoothing; band (RTA) bars
- [ ] 2.4 Follow the default sink when it changes (re-record on `MOVED` or a
  subscribe event), and reconnect when the server restarts
- [ ] 2.5 Colours from termmd's theme
- [ ] 2.6 `gpu.rs` is view4d's; with a third app it belongs in termmd-vulkan
- [x] 2.10 (2026-12-02) Draw with view2dplus's `view2dplus-vector` (by git): `specan-vector`,
  the copy it began as, deleted; pictures and frame times unchanged
