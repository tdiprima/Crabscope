# Crabscope 🦀 
[![made-with-rust](https://img.shields.io/badge/Made%20with-Rust-1f425f.svg)](https://www.rust-lang.org/)

Crabscope shows whole-slide pathology scans (Aperio SVS and other OpenSlide
formats) in a web browser, with smooth pan and zoom from the whole slide down to
single cells. It is a single Rust program that cuts image tiles on demand, with
nothing pre-generated.

## Why it matters

- **Fast.** On the same slide and laptop it served 10–13x more tiles per second
  than openslide-python's reference DeepZoom server with an empty cache. With a
  warm cache it served about 160x more, at 0.8 ms median per tile.
- **Light.** A 4.2 MB binary using about 230 MB of memory, against a 35 MB Python
  install using 0.6–4.5 GB.
- **Standard.** It serves DeepZoom (OpenSeadragon) and IIIF Image API 3.0, so
  existing viewers such as Mirador or caMicroscope can use it.

## Quick start

**You need:** Rust, plus the OpenSlide library, pkg-config and libclang. Setup
commands for macOS and Linux are in [RUNSHEET.md](RUNSHEET.md#1-one-time-setup).

```sh
scripts/fetch-slides.sh    # downloads two free test slides (about 180 MB) into slides/
cargo run --release        # builds (a few minutes the first time) and starts the server
```

Then open **<http://127.0.0.1:3000/>**. Stop the server with `Ctrl+C`.

To serve your own slides, put them in a folder and pass it:
`cargo run --release -- /path/to/slides`.

## What success looks like

The terminal prints the slides it found and the address, then one line per tile
served:

```
slides: CMU-1, CMU-1-Small-Region
open http://127.0.0.1:3000/
CMU-1 warmed 9 tiles in 350 ms
dz/CMU-1/14/20_20 miss 8.7 ms
```

- **In the browser:** pick a slide and a protocol (DeepZoom or IIIF) at the top.
  Scroll to zoom, drag to pan.
- **In the log:** `miss` means the tile was just made; `hit` means it came from
  memory. The last number is the time taken.

## Watch out

- **No login.** Anyone who can reach the server can see every slide. It listens
  on `127.0.0.1` (this machine) only. Do not expose it to a network with patient
  slides.
- **Slide ids come from file names.** `CMU-1.svs` is served as `CMU-1`. Two files
  with the same name but different extensions clash.
- **Memory.** Up to 256 MB of tiles are cached, plus up to 64 MB per slide for a
  small overview image. Plan for this with many slides.
- **IIIF images are capped at 4096 px per side.** Larger requests get `400`.
- **Test slides.** Check the licence on the OpenSlide test-data page before showing
  them outside the department.

## More

| Document | Read it for |
|---|---|
| [RUNSHEET.md](RUNSHEET.md) | Setup, running, options, quick checks, troubleshooting |
| [TECHNICAL.md](TECHNICAL.md) | Endpoints, IIIF details, how it works, tests, benchmark results |

<br>
