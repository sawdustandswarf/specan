# TODO

Smaller open work. Milestones are in [docs/PLAN.md](docs/PLAN.md).

## Publishing

- [ ] Pin `Cargo.lock` to the published termmd and audio commits: build without the local path override, so Cargo fetches them from GitHub
- [ ] On GitHub, check the README: the warning box and the links

## Demo

- [ ] Make the chirp's effect on the time plot (the oscilloscope) easy to see in `--demo`. Today the chirp (200 Hz to 12 kHz every 8 s, at -30 dBFS) is the ripple riding on the 440 Hz wave, about 5% of its height, so it reads as noise. The real noise floor (-90) is under a pixel. Below about 1 kHz the chirp only bends the wave's shape, and it's mixed with the 1 kHz tone on the left channel.
