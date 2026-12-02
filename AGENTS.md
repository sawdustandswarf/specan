# AGENTS.md

Guidance for AI coding assistants (and people) working in this repository.

## What this is

specan is a spectrum analyser, waterfall, oscilloscope and singing tuner. It runs as an embedded app in a pane of termmd (https://github.com/sawdustandswarf/termmd) and draws everything as vector graphics on the CPU. `README.md` covers usage and keys.

## Commands

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all
cargo run -- --demo --png demo.png --size 1000x500 --at 3   # one frame to a PNG; works outside termmd
```

## Dependencies on other repositories

termmd's crates (`termmd-surface`, `termmd-vulkan`), `audio` (https://github.com/sawdustandswarf/audio) and `view2dplus-vector` (https://github.com/sawdustandswarf/view2dplus, all specan's drawing) are **git dependencies** in the workspace `Cargo.toml`, and `Cargo.lock` pins their commits. A change to drawing goes in view2dplus, tested there. To work on them side by side, clone them beside this repository and put a `[patch."https://github.com/sawdustandswarf/termmd"]` / `.../audio` / `.../view2dplus` table with `path` entries in a `.cargo/config.toml` *above* the repositories, never in this one.

## Layout

| Crate | Folder | What |
|---|---|---|
| `specan-dsp` | `dsp/` | FFT, windows, the analyser (dBFS, averaging, held peaks), trigger, pitch and notes |
| `specan` | `app/` | the binary: arguments, sources, the view, waterfall, scope, voice, the termmd connection |

## Docs map

| Read | For |
|---|---|
| `docs/DESIGN.md` | principles, workspace, drawing, analysis; read before a structural change |
| `docs/PLAN.md` | what's done and what's next |
| `TODO.md` | smaller open work, as a checklist |
| termmd's `docs/SURFACE.md` | the embedded-app protocol specan speaks |

## Rules

- **No third-party crates.** Only std, plus termmd's crates and `audio`.
- **Vector graphics.** Everything on screen is a filled path with exact-area anti-aliasing, text included. No bitmaps.
- **Simple first.** Draw on the CPU until profiling says otherwise.
- **Unsafe:** every `unsafe` block carries a `// SAFETY:` comment (clippy `undocumented_unsafe_blocks`).
- **`app/src/gpu.rs` is shared in spirit with view4d.** Keep the two alike; with a third app it moves into `termmd-vulkan` (PLAN 2.6).
- **Keep docs current:** a change to keys or behaviour updates `README.md` and ticks `docs/PLAN.md`.
- **Commits:** only when asked.
