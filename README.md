# Crabscope

A fast whole-slide image (WSI) tile server in Rust. It serves pathology slides as
DeepZoom tiles, cut on demand, to an OpenSeadragon viewer. One binary, no
pre-generated tiles.

## Run

Needs Rust and the OpenSlide C library (`brew install openslide`).

```sh
scripts/fetch-slides.sh   # downloads the OpenSlide CMU test slides into slides/
cargo run --release       # or: cargo run --release -- /path/to/slide/folder
```

Open <http://127.0.0.1:3000/>. The server listens on 127.0.0.1 only: there is no
login yet, so do not expose it on a network with non-public slides.

## Endpoints

| Route | Returns |
|---|---|
| `GET /` | Viewer page (OpenSeadragon 6.1.1, built into the binary) |
| `GET /slides` | Slide ids as JSON |
| `GET /slides/{id}.dzi` | DeepZoom descriptor |
| `GET /slides/{id}_files/{level}/{col}_{row}.jpeg` | One 256 px JPEG tile |

Slide ids are the file names in the slide folder without the extension. Unknown
ids and out-of-range tiles return `404`.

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
cargo test   # needs scripts/fetch-slides.sh first; about 2 s once built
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

It starts the server, measures time to the first tile and peak memory, then runs
two oha passes with 16 connections: **cold** (291 requests sampled from the session
on a fresh server, mostly cache misses) and **warm** (10 s of sustained load, all
cache hits). To compare another DeepZoom server, give its tile URL template and
start command the same way. Without a start command the script benchmarks a
server that is already running and fills in only the oha columns.

To record a new session, run the server, use the viewer, then turn the log into
a session file:

```sh
./target/release/crabscope | tee server.log
awk '$1=="CMU-1" && $2 ~ /^[0-9]+\/[0-9]+_[0-9]+$/ {print $2}' server.log > bench/my-session.txt
```

### Results

`CMU-1.svs` (46000 x 32914 px, 177 MB), MacBook Pro, Intel Core i9-9980HK
(8 cores / 16 threads), 32 GB RAM, macOS 26.7.3. Client and server on the same
machine. Median of 3 runs, 2026-12-12.

| Server | Binary | First tile | Peak RSS | Cold req/s | Cold p50 | Cold p99 | Warm req/s | Warm p50 | Warm p99 |
|---|---|---|---|---|---|---|---|---|---|
| Crabscope 0.1.0 | 4.0 MB | 364 ms | 228 MB | 1321 | 3.54 ms | 69.22 ms | 18373 | 0.82 ms | 1.41 ms |
| Department server | TBD | TBD | TBD | TBD | TBD | TBD | TBD | TBD | TBD |

"First tile" is the time from launch until the first session tile is served,
including opening both test slides and loading the overview of `CMU-1`.

## Layout

```
src/lib.rs              server: routes, tile cutting, cache
src/main.rs             startup
static/                 viewer page and OpenSeadragon (with its licence)
tests/tiles.rs          HTTP tests: tiles, 404s, cache headers
scripts/fetch-slides.sh downloads the test slides
scripts/bench.sh        benchmark
bench/                  recorded sessions
```
