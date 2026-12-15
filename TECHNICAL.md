# Crabscope: Technical Reference

Back to [README.md](README.md). Setup and running: [RUNSHEET.md](RUNSHEET.md).

## Endpoints

| Route | Returns |
|---|---|
| `GET /` | Viewer page (OpenSeadragon 6.1.1, built into the binary) with a DeepZoom/IIIF switch |
| `GET /slides` | Slide ids as JSON |
| `GET /slides/{id}.dzi` | DeepZoom descriptor |
| `GET /slides/{id}_files/{level}/{col}_{row}.jpeg` | One 256 px JPEG tile |
| `GET /iiif/{id}/info.json` | IIIF Image API 3.0 image information |
| `GET /iiif/{id}/{region}/{size}/{rotation}/{quality}.{format}` | IIIF image request |

Slide ids are file names without the extension. Unknown ids and out-of-range
tiles return `404`.

Tile and IIIF image responses carry an `ETag` and
`Cache-Control: private, max-age=86400`. A matching `If-None-Match` gets
`304 Not Modified`. The ETag includes the slide file's size and modification time,
so replacing a slide changes every ETag.

### IIIF

Compliance level 1, plus `regionByPct`, `sizeByPct`, `sizeByConfinedWh`,
`sizeUpscaling` and `jsonldMediaType`:

- region: `full`, `square`, `x,y,w,h`, `pct:x,y,w,h`
- size: `max`, `w,`, `,h`, `w,h`, `!w,h`, `pct:n`, each with optional `^` to upscale
- rotation `0`, quality `default` or `color`, format `jpg`

Unsupported values get `400` with a one-line reason.

Limits:

- Output is capped at 4096 px per side (`maxWidth`/`maxHeight`). `max` is fitted
  to it.
- A request that would read more than 32 MP from one slide level reads a coarser
  level instead, or gets `400` if none is small enough.

Example: `http://127.0.0.1:3000/iiif/CMU-1/full/!800,800/0/default.jpg`

The `id` in `info.json` is built from the request's `Host` header, always with
`http://`. A `Host` value with unexpected characters is replaced by `localhost`.

### CORS

Viewers on another origin (e.g. caMicroscope or Mirador) need CORS. List their
exact origins, comma-separated:

```sh
CRABSCOPE_CORS_ORIGINS=https://viewer.example.org,http://localhost:8080 cargo run --release
```

- Only IIIF responses get CORS headers, and only for a listed `Origin`.
- The server refuses to start if an entry is `*`, `null` or not `http(s)://`.
- No other environment variables are read.

## How it works

Every request becomes one question: "this rectangle of the full-size slide, at
this output size". DeepZoom and IIIF then share one code path:

1. **Validate.** Unknown ids give `404`. Bad tile addresses give `404`. Bad IIIF
   parameters give `400`. Ids are looked up in a map built at startup and are never
   used as file paths.
2. **Cache check.** A matching browser ETag gives `304`. Otherwise the server looks
   in an in-memory cache of finished JPEGs (256 MiB, `moka`), keyed by the resolved
   request, so `full` and `0,0,W,H` share an entry.
3. **Pick the slide level.** It uses the coarsest stored level with enough detail.
   OpenSlide reports levels as e.g. 4.0002x rather than 4x, so an exact
   `downsample <= wanted` test (used by `openslide-rs` and openslide-python) falls
   back to a finer level and reads up to 16x more pixels. Crabscope allows 1%.
4. **Read pixels.** Reads from the coarsest level are cut from an in-memory copy of
   that level (the "overview", kept if at most 64 MiB). All other reads go through
   OpenSlide.
5. **Resize** with SIMD Lanczos3 (`fast_image_resize`), the same filter as
   openslide-python. **Encode** as JPEG, quality 80.
6. **Store and send.** Concurrent requests for the same missing tile render it once.
   Rendering runs off the async worker threads.

At startup the server opens every slide in the folder and keeps it open. A
background thread loads each overview and pre-makes the tiles for the DeepZoom
levels where the whole slide is one tile (levels 0–8 on `CMU-1`). This takes about
350 ms per slide.

### Viewer settings

The viewer page (`static/index.html`) changes three OpenSeadragon 6.1.1 defaults:

| Option | Default | Crabscope | Effect |
|---|---|---|---|
| `maxTilesPerFrame` | 1 | 24 | Requests tiles in parallel. With the default, tiles load one after another once a zoom ends. |
| `immediateRender` | false | true | Loads only the zoom level being shown, not each level in between. |
| `animationTime` | 1.2 s | 0.6 s | Shorter zoom and pan glide. |

Measured in Chrome on `CMU-1`, zooming into a spot not visited before (2.5x
display density):

| Zoom steps | Defaults | These settings |
|---|---|---|
| First 3 steps from the whole-slide view | 1.2–6.7 s | 1.0–1.6 s |
| Deeper steps, down to full resolution | 1.1–7.1 s | 0.46–0.62 s |

The time is measured from the start of the zoom until no tiles are loading. The
server was not the bottleneck: with every tile already cached on the server,
zooms took just as long. The remaining limit on the first steps is the browser
fetching about 100 tiles per view over HTTP/1.1, about 6 at a time. Tiles of
512 px cut the request count by two-thirds but were slower to produce, so overall
time did not improve.

## Command line and exit codes

```
crabscope [SLIDE_FOLDER]     # default: slides
```

- Listens on `127.0.0.1:3000`. This is fixed in `src/main.rs` (`ADDR`).
- Files OpenSlide cannot read are skipped. Slides that fail to open are logged
  (`skipping {id}: ...`) and skipped.

| Exit code | When |
|---|---|
| 1 | Slide folder unreadable or has no slides; bad `CRABSCOPE_CORS_ORIGINS`; port in use; server error |

There is no graceful shutdown: `Ctrl+C` ends the process by signal (most shells
report exit status 130).

## Limitations

- No authentication. Loopback only.
- JPEG output only. No IIIF rotation, mirroring, `gray`/`bitonal` quality, or PNG.
- No ICC color-profile conversion.
- The IIIF `id` is always `http://`. It needs a configurable public URL to sit
  behind an HTTPS proxy.
- Slides whose coarsest level is over 64 MiB have no in-memory overview, so their
  zoomed-out tiles read through OpenSlide and are slower.
- The cache size, tile size (256), JPEG quality (80) and limits are constants in
  `src/lib.rs` and `src/iiif.rs`.

## Tests

```sh
cargo test   # needs scripts/fetch-slides.sh first
```

- `src/iiif.rs`: IIIF region, size and rotation parsing, and `info.json` (pure
  functions).
- `src/lib.rs`: level choice with the 1% tolerance, the read limit, overview crops
  matching direct OpenSlide reads, and warm-up.
- `tests/tiles.rs`: HTTP tests for DeepZoom and IIIF, `404`/`400` cases, cache,
  ETags and CORS.

Dev builds are optimized (`[profile.dev]` in `Cargo.toml`) because image code is
about 20x slower unoptimized.

## Benchmark

`bench/cmu1-session.txt` holds 291 tile requests recorded from a real viewer
session on `CMU-1.svs`: zoom into four spots down to full resolution, pan, zoom
out. `scripts/bench.sh` replays it with [oha](https://github.com/hatoo/oha)
(`cargo install oha --locked`):

```sh
cargo build --release
scripts/bench.sh crabscope 'http://127.0.0.1:3000/slides/CMU-1_files/{tile}.jpeg' -- ./target/release/crabscope
```

The script:

1. starts the server and measures the time to the first tile;
2. samples peak memory every 0.2 s, summed over the server and any worker processes;
3. runs two oha passes with 16 connections:
   - **cold:** 291 requests sampled from the session on a fresh server, mostly cache misses;
   - **warm:** 10 s of sustained load, all cache hits;
4. stops the server and prints one markdown table row.

To compare another DeepZoom server, give its tile URL template and start command
the same way. Without a start command, the script benchmarks a server that is
already running and fills in only the oha columns. It refuses to start if
something already answers on the URL.

Environment variables:
- `SESSION`: session file (default `bench/cmu1-session.txt`)
- `CONCURRENCY`: connections (default 16)
- `WARM`: warm-pass duration (default `10s`)

To record a new session, run the server, use the viewer in DeepZoom mode, then
turn the log into a session file:

```sh
./target/release/crabscope | tee server.log
awk 'sub("^dz/CMU-1/", "", $1) {print $1}' server.log > bench/my-session.txt
```

### Results

Test setup:
- Slide: `CMU-1.svs` (46000 x 32914 px, 177 MB).
- Machine: MacBook Pro, Intel Core i9-9980HK (8 cores / 16 threads), 32 GB RAM,
  macOS 26.7.3, OpenSlide 4.0.1.
- Client and server on the same machine.
- Median of 3 runs per server, 2026-12-12. Crabscope was re-measured after IIIF
  was added; the results were within run-to-run noise.

| Server | Install size | First tile | Peak memory | Cold req/s | Cold p50 | Cold p99 | Warm req/s | Warm p50 | Warm p99 |
|---|---|---|---|---|---|---|---|---|---|
| **Crabscope 0.1.0** | 4.2 MB binary | 335 ms | 227 MB | **1359** | **3.21 ms** | **69.6 ms** | **19050** | **0.80 ms** | **1.30 ms** |
| openslide-python, Flask dev server | 35 MB venv | 503 ms | 625 MB | 131 | 75.6 ms | 358 ms | 118 | 83.4 ms | 423 ms |
| openslide-python, gunicorn, 16 workers | 35 MB venv | 449 ms | 4465 MB | 108 | 93.9 ms | 483 ms | 116 | 89.9 ms | 430 ms |

- "First tile": time from launch until the first session tile is served.
- "Cold" and "warm" are the same for openslide-python: it has no tile cache.
- 16 gunicorn workers do not help: each tile costs about 90 ms of CPU and the
  machine has 8 cores. Part of that cost is the level-selection issue: for DeepZoom
  levels 12 and 14 of this slide, openslide-python reads 1024 x 1024 px where
  256 x 256 would do.

### Baseline

The department's servers (QuIP, Halcyon) were not available to run here. The
baseline is the DeepZoom example server that ships with openslide-python v1.4.7.
Both servers used the same OpenSlide library and the same settings, so they serve
the same tile grid:
- 256 px tiles, no overlap
- JPEG quality 80
- full slide area
- no ICC color conversion

To reproduce, in any scratch folder:

```sh
python3 -m venv venv
venv/bin/pip install openslide-python==1.4.7 flask==3.1.3 gunicorn==27.0.1
mkdir -p src/templates
base=https://raw.githubusercontent.com/openslide/openslide-python/v1.4.7/examples/deepzoom
curl -fL -o src/deepzoom_server.py $base/deepzoom_server.py
curl -fL -o src/templates/slide-multipane.html $base/templates/slide-multipane.html
```

Then run the commands below from the Crabscope folder. Set `B` to that scratch
folder and `S` to the absolute path of `slides/CMU-1.svs`. Port 5050 is used
because macOS AirPlay takes port 5000.

```sh
scripts/bench.sh flask-dev 'http://127.0.0.1:5050/slide_files/{tile}.jpeg' -- \
  $B/venv/bin/python -I $B/src/deepzoom_server.py -p 5050 -s 256 -e 0 -Q 80 -B --color-mode ignore $S
scripts/bench.sh gunicorn-16 'http://127.0.0.1:5050/slide_files/{tile}.jpeg' -- \
  $B/venv/bin/gunicorn -w 16 -b 127.0.0.1:5050 --chdir $B/src \
  "deepzoom_server:create_app(config={'DEEPZOOM_SLIDE': '$S', 'DEEPZOOM_TILE_SIZE': 256, 'DEEPZOOM_OVERLAP': 0, 'DEEPZOOM_TILE_QUALITY': 80, 'DEEPZOOM_LIMIT_BOUNDS': False, 'DEEPZOOM_COLOR_MODE': 'ignore'})"
```

## Reader shootout: OpenSlide against wsi-rs

Crabscope reads slides through OpenSlide. `bench/readers` times the same reads
through [wsi-rs](https://crates.io/crates/wsi-rs) 0.9.2, a pure-Rust reader, to
see whether a swap would pay. It is a separate package because wsi-rs needs
Rust 1.99. To run it, see [RUNSHEET.md](RUNSHEET.md), step 8.

Each read is a rectangle of one slide level decoded to RGB8, as in Crabscope's
render path (`read_image_rgb` for OpenSlide, `read_region` then `into_rgb` for
wsi-rs). Resizing and JPEG encoding are not timed. The workloads:

- **Random tiles:** 200 grid-aligned 256 px tiles from the middle 60% of level 0.
- **Panning:** a 12 x 12 block of neighboring 256 px tiles at the center of level 0.
- **Region:** eight 2048 px squares from level 0.
- **8 threads:** 800 random 256 px tiles of level 0, read by 8 threads sharing one handle.

Every round opens a fresh handle, so each library's tile cache starts empty.
Rounds alternate between the libraries; the fastest of 3 counts. The file cache
is warm. Both libraries keep their default cache sizes.

### Results

Test setup: the machine above, OpenSlide 4.0.1 through openslide-rs 3.0.0,
wsi-rs 0.9.2 with no GPU feature, Rust 1.99.0, 2026-12-15. Slides are from the
[OpenSlide test data](https://openslide.cs.cmu.edu/download/openslide-testdata/).

Times are milliseconds per read, OpenSlide / wsi-rs. Speedup is OpenSlide time
divided by wsi-rs time: above 1 means wsi-rs is faster.

| Slide | Codec | Random tiles | Speedup | Panning speedup | Region speedup | 8 threads | Speedup | Same pixels |
|---|---|---|---:|---:|---:|---|---:|---|
| Aperio `CMU-1.svs` | JPEG | 2.62 / 0.22 | 11.9x | 17.8x | 49.9x | 0.41 / 0.09 | 4.4x | yes |
| Generic TIFF `CMU-1.tiff` | JPEG | 2.74 / 0.26 | 10.7x | 13.9x | 43.1x | 0.42 / 0.11 | 4.0x | yes |
| Hamamatsu `CMU-1.ndpi` | JPEG | 11.16 / 2.75 | 4.1x | 8.2x | 9.7x | 1.53 / 0.93 | 1.6x | yes |
| Hamamatsu `CMU-2.ndpi` | JPEG | 67.53 / 2.85 | 23.7x | 36.6x | 17.3x | 3.89 / 1.05 | 3.7x | yes |
| Philips `Philips-1.tiff` | JPEG | 3.73 / 1.41 | 2.6x | 5.8x | 30.2x | 0.60 / 0.56 | 1.07x | yes |
| Trestle `CMU-1.tif` | JPEG | 5.70 / 1.35 | 4.2x | 3.8x | 4.0x | 0.76 / 0.69 | 1.10x | yes |
| Aperio `CMU-1-JP2K-33005.svs` | JPEG 2000 | 9.15 / 3.95 | 2.3x | 1.4x | 5.4x | 1.42 / 4.54 | 0.31x | yes (max difference 1) |
| Aperio `JP2K-33003-1.svs` | JPEG 2000 | 5.75 / 5.07 | 1.14x | 1.4x | 11.8x | 0.81 / 1.48 | 0.55x | yes (max difference 2) |
| DICOM `JP2K-33003-1` | JPEG 2000 | 5.35 / 4.95 | 1.08x | 1.15x | 6.0x | 0.81 / 1.46 | 0.56x | no (mean difference 62) |
| Mirax `CMU-1.mrxs` | JPEG | 0.92 / 0.51 | 1.8x | 5.3x | 2.3x | 0.15 / 0.26 | 0.59x | no (mean difference 217) |

"Same pixels" compares 20 of the random tiles, per 8-bit channel.

Every workload, including open time, middle-level tiles and 8-thread panning:
[bench/readers-results.md](bench/readers-results.md).

What the numbers say:

- **JPEG slides, one read at a time:** wsi-rs is 2.6x to 24x faster per tile.
- **JPEG slides, 8 threads:** three slides are 3.7x to 4.4x faster, three are
  1.07x to 1.6x.
- **JPEG 2000, one read at a time:** 1.08x to 2.3x faster per tile.
- **JPEG 2000, 8 threads:** wsi-rs is 2x to 3x slower than OpenSlide. The cause
  was not investigated.
- **DICOM and Mirax:** the libraries return different pixels for the same
  request, so those speedups are not like for like. Which library is wrong was
  not checked.

Crabscope renders tiles in parallel, so the 8-thread column is the closest to
the server under load. There wsi-rs is at least 2x faster on 3 of the 10 slides
and slower on 4.

Three more slides gave no comparison:

- **Olympus `OS-2.vsi`:** OpenSlide 4.0.1 does not read VSI. wsi-rs does:
  15.1 ms per random tile, 4.9 ms with 8 threads.
- **Ventana `Ventana-1.bif`:** OpenSlide fails with `Bad direction attribute
  "LEFT"`. wsi-rs opens it; its output was not verified.
- **Leica `Leica-1.scn`:** the libraries report different level sizes
  (OpenSlide 53130 x 153470, wsi-rs 36832 x 38432), so it was skipped.

Limits of this test: 13 files but few distinct specimens (`CMU-1` appears in six
formats), all public test slides, one machine, and one run of 3 rounds.

## Project layout

```
src/main.rs             startup: slide folder, CORS setting, listener
src/lib.rs              server: routes, tile cutting, cache
src/iiif.rs             IIIF request parsing and info.json
static/                 viewer page and OpenSeadragon (with its licence)
tests/tiles.rs          HTTP tests
scripts/fetch-slides.sh downloads the test slides
scripts/bench.sh        benchmark
bench/                  recorded sessions, shootout results
bench/readers/          reader shootout: OpenSlide against wsi-rs
scripts/fetch-bench-slides.sh  downloads the shootout slides into bench/slides/
scripts/bench-readers.sh       runs the shootout
```

<br>
