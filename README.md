# Crabscope

A fast whole-slide image (WSI) tile server in Rust. It serves pathology slides
over DeepZoom and the IIIF Image API 3.0, cut on demand, to OpenSeadragon or any
IIIF viewer. One binary, no pre-generated tiles.

## Run

Needs Rust and the OpenSlide C library (`brew install openslide`).

```sh
scripts/fetch-slides.sh   # downloads the OpenSlide CMU test slides into slides/
cargo run --release       # or: cargo run --release -- /path/to/slide/folder
```

Open <http://127.0.0.1:3000/>. The server listens on 127.0.0.1 only: there is no
login yet, so do not expose it on a network with non-public slides.

Full setup, options and troubleshooting: [RUNSHEET.md](RUNSHEET.md).

## Endpoints

| Route | Returns |
|---|---|
| `GET /` | Viewer page (OpenSeadragon 6.1.1, built into the binary) |
| `GET /slides` | Slide ids as JSON |
| `GET /slides/{id}.dzi` | DeepZoom descriptor |
| `GET /slides/{id}_files/{level}/{col}_{row}.jpeg` | One 256 px JPEG tile |
| `GET /iiif/{id}/info.json` | IIIF Image API 3.0 image information |
| `GET /iiif/{id}/{region}/{size}/{rotation}/{quality}.{format}` | IIIF image request |

Slide ids are the file names in the slide folder without the extension. Unknown
ids and out-of-range tiles return `404`. The viewer page switches between
DeepZoom and IIIF.

### IIIF

Compliance level 1, plus `regionByPct`, `sizeByPct`, `sizeByConfinedWh`,
`sizeUpscaling` and `jsonldMediaType`:

- region: `full`, `square`, `x,y,w,h`, `pct:x,y,w,h`
- size: `max`, `w,`, `,h`, `w,h`, `!w,h`, `pct:n`, each with optional `^` to upscale
- rotation `0`, quality `default` or `color`, format `jpg`

Output is capped at 4096 px per side (`maxWidth`/`maxHeight`; `max` is fitted to
it). A request that would read more than 32 MP from the slide reads a coarser
level instead, or gets `400` if none is small enough. Unsupported values get
`400`. IIIF responses are cached and carry ETags like tiles.

Example: `http://127.0.0.1:3000/iiif/CMU-1/full/!800,800/0/default.jpg`

The `id` in `info.json` is built from the request's `Host` header. Viewers on
another origin (e.g. caMicroscope or Mirador) need CORS; list their exact origins:

```sh
CRABSCOPE_CORS_ORIGINS=https://viewer.example.org,http://localhost:8080 cargo run --release
```

Wildcards and `null` are refused. Only IIIF responses get CORS headers.

## How it is fast

- Slides stay open; tiles go to a 256 MiB in-memory cache, and the browser gets
  `ETag` and `Cache-Control` so it re-validates instead of re-downloading.
- Each tile reads from the coarsest slide level that has enough detail. OpenSlide
  reports levels as e.g. 4.0002x instead of 4x, which made `openslide-rs` read up
  to 16x more pixels than needed; Crabscope corrects that with a 1% tolerance.
- The coarsest slide level is kept in memory (up to 64 MiB) and zoomed-out tiles
  are cut from it instead of decoded again. Tiles where the whole slide is one
  tile are made at startup.
- Resizing uses SIMD Lanczos3 (`fast_image_resize`), the same filter as
  openslide-python.

## Test

```sh
cargo test   # needs scripts/fetch-slides.sh first; about 3 s once built
```

## Benchmark

`bench/cmu1-session.txt` holds 291 tile requests recorded from a real viewer
session on `CMU-1.svs`: zoom into four spots down to full resolution, pan, zoom
out. `scripts/bench.sh` replays it with [oha](https://github.com/hatoo/oha)
(`cargo install oha --locked`):

```sh
cargo build --release
scripts/bench.sh crabscope 'http://127.0.0.1:3000/slides/CMU-1_files/{tile}.jpeg' -- ./target/release/crabscope
```

It starts the server, measures time to the first tile and peak memory (the
server plus any worker processes), then runs
two oha passes with 16 connections: **cold** (291 requests sampled from the session
on a fresh server, mostly cache misses) and **warm** (10 s of sustained load, all
cache hits). To compare another DeepZoom server, give its tile URL template and
start command the same way. Without a start command the script benchmarks a
server that is already running and fills in only the oha columns.

To record a new session, run the server, use the viewer in DeepZoom mode, then
turn the log into a session file:

```sh
./target/release/crabscope | tee server.log
awk 'sub("^dz/CMU-1/", "", $1) {print $1}' server.log > bench/my-session.txt
```

### Results

`CMU-1.svs` (46000 x 32914 px, 177 MB), MacBook Pro, Intel Core i9-9980HK
(8 cores / 16 threads), 32 GB RAM, macOS 26.7.3, OpenSlide 4.0.1. Client and
server on the same machine. Median of 3 runs per server, 2026-12-12. Crabscope
was re-measured after IIIF was added; the results were within run-to-run noise.

| Server | Install size | First tile | Peak memory | Cold req/s | Cold p50 | Cold p99 | Warm req/s | Warm p50 | Warm p99 |
|---|---|---|---|---|---|---|---|---|---|
| **Crabscope 0.1.0** | 4.2 MB binary | 335 ms | 227 MB | **1359** | **3.21 ms** | **69.6 ms** | **19050** | **0.80 ms** | **1.30 ms** |
| openslide-python, Flask dev server | 35 MB venv | 503 ms | 625 MB | 131 | 75.6 ms | 358 ms | 118 | 83.4 ms | 423 ms |
| openslide-python, gunicorn, 16 workers | 35 MB venv | 449 ms | 4465 MB | 108 | 93.9 ms | 483 ms | 116 | 89.9 ms | 430 ms |

On this session Crabscope serves 10–13x the requests per second of
openslide-python with cold caches and about 160x with warm ones. It answers in
3 ms instead of 75–94 ms (median), and uses about a third of the memory of the
single-process server.

- "First tile": time from launch until the first session tile is served.
- "Peak memory": highest total RSS of the server and its worker processes,
  sampled every 0.2 s.
- "Cold" and "warm" are the same for openslide-python: it has no tile cache,
  so every request reads the slide again.
- 16 gunicorn workers do not help: each tile costs ~90 ms of CPU and the
  machine has 8 cores. Part of that cost is the level-selection issue above:
  openslide-python's DeepZoom also reads 1024 x 1024 px from a finer level for
  DeepZoom levels 12 and 14 of this slide, where 256 x 256 px would do.

#### Baseline

The department's servers (QuIP, Halcyon) were not available to run here, so
the baseline is the DeepZoom example server that ships with openslide-python
v1.4.7, the reference DeepZoom implementation. Both servers use the same
OpenSlide library, 256 px tiles, no overlap, JPEG quality 80, the full slide
area and no ICC color conversion, so they serve the same tile grid. To
reproduce (in any scratch folder):

```sh
python3 -m venv venv
venv/bin/pip install openslide-python==1.4.7 flask==3.1.3 gunicorn==27.0.1
mkdir -p src/templates
base=https://raw.githubusercontent.com/openslide/openslide-python/v1.4.7/examples/deepzoom
curl -fL -o src/deepzoom_server.py $base/deepzoom_server.py
curl -fL -o src/templates/slide-multipane.html $base/templates/slide-multipane.html
```

Then, from the Crabscope folder, with `B` set to that scratch folder and `S` to
the absolute path of `slides/CMU-1.svs` (port 5000 is taken by macOS AirPlay):

```sh
scripts/bench.sh flask-dev 'http://127.0.0.1:5050/slide_files/{tile}.jpeg' -- \
  $B/venv/bin/python -I $B/src/deepzoom_server.py -p 5050 -s 256 -e 0 -Q 80 -B --color-mode ignore $S
scripts/bench.sh gunicorn-16 'http://127.0.0.1:5050/slide_files/{tile}.jpeg' -- \
  $B/venv/bin/gunicorn -w 16 -b 127.0.0.1:5050 --chdir $B/src \
  "deepzoom_server:create_app(config={'DEEPZOOM_SLIDE': '$S', 'DEEPZOOM_TILE_SIZE': 256, 'DEEPZOOM_OVERLAP': 0, 'DEEPZOOM_TILE_QUALITY': 80, 'DEEPZOOM_LIMIT_BOUNDS': False, 'DEEPZOOM_COLOR_MODE': 'ignore'})"
```

## Layout

```
src/lib.rs              server: routes, tile cutting, cache
src/iiif.rs             IIIF request parsing and info.json
src/main.rs             startup
static/                 viewer page and OpenSeadragon (with its licence)
tests/tiles.rs          HTTP tests: DeepZoom and IIIF, errors, cache, ETags, CORS
scripts/fetch-slides.sh downloads the test slides
scripts/bench.sh        benchmark
bench/                  recorded sessions
```

<br>
