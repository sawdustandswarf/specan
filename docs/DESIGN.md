# specan — Design

A spectrum analyser shown in a pane of termmd. The work, step by step, is in
[PLAN.md](PLAN.md).

## Principles

1. **Our own code**, as in termmd: zero third-party crates. termmd's
   `termmd-surface`, `termmd-vulkan`, `termmd-font` and `termmd-deflate`, and
   `audio`, are ours (git dependencies, see the workspace `Cargo.toml`).
2. **A guest in termmd.** specan is an embedded app: its own process, drawing
   into a surface termmd composites (termmd's docs/SURFACE.md).
3. **Vector graphics.** Everything on screen is a path filled with exact-area
   anti-aliasing: the trace, the grid, the markers, and the text, from glyph
   outlines. It looks the same at any pane size; nothing is a bitmap.
4. **Simple first.** Draw on the CPU until that is too slow (`--png` of the demo
   at 1000×500, 31 analyses and a frame, takes 0.13 s in a release build).

## Workspace

```
dsp/     specan-dsp     FFT (radix 2), windows, the Analyser: dBFS, averaging, held peaks;
                        an oscilloscope's rising-edge trigger
app/     specan         the binary: arguments, sources, the view, the termmd connection
(git)    audio          sound in and out: PulseAudio's native protocol (PipeWire serves it), WAV
(git)    view2dplus-vector  2D vector graphics on the CPU: paths, fills, paint, strokes,
                        text from termmd-font, PNG (was specan-vector, this repository's own)
```

## Drawing

`view2dplus-vector`'s rasterizer is the signed-area accumulation of font-rs and
stb_truetype: each edge adds, to the pixels it crosses, the area to its right
it covers, signed by direction; a running sum along each row gives each pixel
its winding number, fractional at edges. Non-zero takes `min(|w|, 1)`, even-odd
folds it. Curves are flattened to within 0.1 px first. Only the path's bounds
within the clip are accumulated; edges left of the region are clamped to its
left edge (after splitting where they cross it), which keeps their winding.

Strokes are shapes: a rectangle per segment and a disc per join (specan uses round
joins), all wound the
same way, so filled non-zero their overlaps merge. Text is each glyph's outline
(TrueType or CFF, from termmd-font), scaled and placed with advances and
kerning, filled non-zero.

Pixels are BGRA, premultiplied: what termmd's `AR24` buffers want. As in view4d,
each frame is drawn into a host-visible staging buffer and the GPU copies it into
a dma-buf termmd shows (`app/src/gpu.rs`, view4d's).

## Analysing

**Every sample is analysed** (`app/src/feed.rs`). Each frame pulls every frame
the source has that it hasn't taken, by number (`audio::Tap::read`), into a
history; a cursor then walks it block by block, each block an FFT's size, each
a hop on from the last, until no whole block is left. The hop is half the FFT
(a Hann window's overlap) or 50 ms, whichever is less, so even at 65536 points
the spectrum changes twenty times a second, and no sample falls between blocks.
The history keeps what the cursor and the time plot still need.

Each block (mixed or one channel) is windowed, transformed, and each bin scaled
by 2/Σw so a sine's bin reads its amplitude (DC and Nyquist by half that). Power
is averaged by a time constant over sound time, `p ← now + (p − now)·e^(−hop/τ)`,
so the averaging doesn't depend on the frame rate or the hop; held peaks fall at
20 dB/s of sound.

**The books.** Analysis gets 8 ms a frame; blocks that don't fit wait for the
next (the *backlog*, frames come and not yet analysed). The *load* is analysis
time per second of sound. If the reader falls further behind than the tap's ring
holds (4 s), the ring overwrites frames before they are read: `Tap::read` says so
(`Gap::Gone`), they are counted *lost*, and taking goes on from the oldest held.
The *input rate* is frames counted over two seconds of wall time, which shows
sound lost before it reached us (or a clock that isn't the rate it says). A
freeze skips frames on purpose: after it, taking starts again from the newest,
nothing counted lost. The monitor line shows these with the frames shown a
second.

**Auto size.** As in a spectrum analyser that had to fit a slow CPU: in auto (the
default) the FFT doubles, up to 65536, while the load is under 20% with no
backlog, and halves when the load passes 50% or the backlog passes 250 ms; at most
once every 1.5 s. With the hop held at 50 ms, doubling about doubles the load, so
it settles below the line where it would shrink. A fixed size (`[` `]`, `--fft N`)
is kept whatever the load: then the backlog and lost frames show what the CPU
can't do. The strongest peak is found between bins by a
parabola through the three bins around it (the flat top's bin is already the
level).

On screen each pixel column shows the loudest bin it covers, or where a column is
narrower than a bin (the low end of a log axis), the level between bins.

## The waterfall

Under the spectrum, on its frequency axis, the spectrum's history
(`app/src/waterfall.rs`): a row each 50 ms of sound, the newest at the top. A row
is the loudest each bin was over the blocks of its 50 ms, so a click between
rows still shows. Rows are gathered per bin as blocks are analysed, then made
one level per pixel column of the axis as it is then, and kept with that axis: a
zoom or pan maps old rows to the new axis by frequency (columns outside what a
row covered stay dark), so the history survives it. Levels are coloured over the
spectrum's dB scale (a palette like inferno, from the plot's background to pale
yellow), so ↑ ↓ and `+` `-` recolour the history too.

It is the one picture made of pixels: a spectrogram is an image, a level per
cell, so rows are written straight into the canvas. Its time labels and the
pointer's readout (frequency, level, how long ago) are paths as everything else.

The panels share the height: spectrum 42%, waterfall 28%, time plot 30% with
both shown; a panel too small to read is left out, the time plot first.

## The voice

A singer followed (`dsp/src/pitch.rs`, `dsp/src/note.rs`, `app/src/voice.rs`).
The FFT's loudest bin won't do: a voice's fundamental is often quieter than its
second harmonic (the demo voice's is 20 dB under it), which reads an octave
up, and an 8192 FFT's bins are a semitone wide at 100 Hz. So the pitch is found
in time, by the McLeod Pitch Method, as tuners do:

- Windows of 2048 frames (43 ms, two periods of 50 Hz), a new one every 10 ms,
  from the feed on a cursor of their own, so every sample is looked at,
  whatever the FFT's size. Their time counts in the load.
- The normalised square difference function, nsdf(τ) = 2r(τ)/m(τ): r is the
  autocorrelation, by the FFT of the window zero-padded to twice its length,
  |X|², and back (`Fft::inverse`); m(τ), the energy of the overlap, shrinks
  lag by lag.
- The period: of the highest peaks between the function's zero crossings, the
  first within 90% of the highest (earlier, lower ones are fractions of the
  period), placed between lags by a parabola: a fraction of a cent. Its
  height is the clarity. Voiced at clarity 0.8 and -50 dBFS, 60 to 1500 Hz.

What it makes: a median of five steadies the pitch (one window's octave slip
doesn't show); a semitone held 100 ms is a note, which ends on another or on
50 ms unvoiced. Each note keeps its mean error and spread in cents (vibrato is
spread, not error). The score counts time in notes, not glides between them:
within ±10¢ is in tune (green), ±25¢ fair (amber), beyond off (red). The
reference is the nearest equal-tempered semitone to A4 (`--a4`, 440);
`Reference` is where a key and scale will go.

Shown in the detailed view (the default, everything there is): the note and
its error at the fundamental on the spectrum, harmonics 2 to 8 ticked along the
top, the readout under the source's name, and the pitch drawn over the
waterfall (`n`): at its frequency on the shared axis and at the row of its
time (rows carry the sound time of their newest block, the pitch its
window's middle), coloured by its error over a dark edge, each note's ideal
frequency a faint line beside it. Under the pitch, a line at every
semitone (each C stronger, A0 to C8) and the notes named under the waterfall
as the zoom gives room: every note, the white keys, or the Cs. The pitch moves with the waterfall, so no
scrolling panel of its own is needed there. The singing view (`p`, `--sing`)
has only the tuner, the score and a pitch trail on a semitone grid; the rest goes on being analysed,
so switching back is instant.

## The time plot

Under the spectrum, the same samples as a waveform (`app/src/scope.rs`). Each
frame takes as many of the newest samples as the FFT or the time plot needs,
whichever is more, mixed or one channel as the spectrum's are, so the two always
show the same sound (and freeze together).

Its trigger has a scope's three modes. **Auto** (the default) starts a sweep at
a rising edge when there is one and runs free (the newest samples) when there
isn't, so it always shows something. **Normal** starts only at an edge and
otherwise keeps the last triggered sweep up ("waiting"), for catching a
transient. **Off** always runs free. In auto and normal the sweep starts at the latest rising
zero crossing that leaves a whole sweep after it, found to a fraction of a sample
(`specan_dsp::trigger`), so a steady wave stands still. It arms below -10% of
the block's peak and fires on the next rise through zero, so noise near zero
doesn't trigger it twice. It looks back a sweep or 50 ms, whichever is longer,
so it finds a period of anything down to 20 Hz.

Its gain is auto by default: the largest 1-2-5 step from ×1 to ×1000 that keeps
the sweep's largest sample inside 90% of the half height. It drops at once when
the wave grows, so nothing clips, and rises only once the wave has stayed small
for a second, so the scale doesn't flicker with every dip. The level labels
follow the gain. `v` steps through auto and the fixed gains.

A sweep with two samples or fewer to a pixel column is a line through the
samples; with more, each column is the band from its least sample to its most,
at least a pixel tall, as a scope's phosphor would show it.

## Sound

`audio` speaks PulseAudio's native protocol over its Unix socket, without
shared memory, so samples arrive in the packets; PipeWire's `pipewire-pulse`
serves the same protocol. specan asks for 48 kHz stereo float and the server
converts. A `Tap` reads the stream in a thread into a ring of the last second,
from which each frame takes what it needs without waiting. The default source is
the default sink's monitor: the spectrum of what is playing.

Files and the demo signal have a clock instead: the frame takes the block that
ends at the clock's time, so a file runs at its own rate whatever the frame rate.
