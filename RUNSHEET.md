# Crabscope Runsheet

Back to [README.md](README.md). Endpoints, internals and benchmark results:
[TECHNICAL.md](TECHNICAL.md).

Run every command from the `Crabscope/` folder.

## 1. One-time setup

| Need | macOS | Debian/Ubuntu |
|---|---|---|
| Rust (stable, edition 2024) | `curl https://sh.rustup.rs -sSf \| sh` | same |
| OpenSlide C library | `brew install openslide` | `sudo apt install libopenslide-dev` |
| pkg-config (finds OpenSlide at build time) | `brew install pkg-config` | `sudo apt install pkg-config` |
| libclang (generates the OpenSlide bindings) | `xcode-select --install` | `sudo apt install libclang-dev` |

Check the setup:

```sh
cargo --version
pkg-config --modversion openslide   # should print 4.x
```

## 2. Get the test slides

```sh
scripts/fetch-slides.sh
```

This downloads `CMU-1-Small-Region.svs` (1.9 MB) and `CMU-1.svs` (177 MB) into
`slides/`. Run it again any time: it skips finished files and resumes broken
downloads.

## 3. Test

```sh
cargo test
```

Expect all tests to pass, in about 3 s after the first build. The tests need the
slides from step 2.

## 4. Build and run

```sh
cargo run --release
```

The first build takes a few minutes. When the server is ready it prints:

```
slides: CMU-1, CMU-1-Small-Region
open http://127.0.0.1:3000/
CMU-1 warmed 9 tiles in 350 ms
```

Open <http://127.0.0.1:3000/>. Pick a slide and a protocol (DeepZoom or IIIF) at
the top. Scroll to zoom, drag to pan.

Stop the server with `Ctrl+C`.

To run the built binary on its own without cargo: `./target/release/crabscope`.

## 5. Options

| What | How |
|---|---|
| Serve a different slide folder | `cargo run --release -- /path/to/slides` |
| Let an IIIF viewer on another site use the API | `CRABSCOPE_CORS_ORIGINS=https://viewer.example.org cargo run --release` (comma-separated exact origins; `*` is refused) |

The address is fixed at `127.0.0.1:3000` (`ADDR` in `src/main.rs`). There is no
login, so keep it on localhost unless every slide is public.

## 6. Quick checks while it runs

```sh
curl http://127.0.0.1:3000/slides                                   # slide ids
curl http://127.0.0.1:3000/iiif/CMU-1/info.json                     # IIIF info
curl -o thumb.jpg 'http://127.0.0.1:3000/iiif/CMU-1/full/!800,800/0/default.jpg'
```

The terminal logs every tile: its key, `hit` or `miss`, and how long it took.

## 7. Benchmark (optional)

```sh
cargo install oha --locked     # once
cargo build --release
scripts/bench.sh crabscope 'http://127.0.0.1:3000/slides/CMU-1_files/{tile}.jpeg' -- ./target/release/crabscope
```

The server must not already be running: the script starts and stops its own. See
[TECHNICAL.md](TECHNICAL.md#benchmark) for the column meanings and how to
benchmark other servers.

## 8. Reader shootout: OpenSlide against wsi-rs (optional)

Times the same region reads through OpenSlide and the pure-Rust
[wsi-rs](https://crates.io/crates/wsi-rs). It lives in its own package,
`bench/readers`, so it does not change how Crabscope builds.

```sh
rustup toolchain install 1.99.0      # once: wsi-rs needs Rust 1.99 or newer
scripts/fetch-bench-slides.sh        # once: 13 public test slides, 2.9 GB, into bench/slides/
RUSTUP_TOOLCHAIN=1.99.0 scripts/bench-readers.sh > results.md
```

The run takes about 8 minutes. `results.md` gets a markdown table with one row
per slide and workload: milliseconds per read for each library, and the wsi-rs
speedup (above 1 means wsi-rs is faster). The terminal shows each slide's levels
and a pixel comparison of 20 tiles; a mean difference far above 0 means the two
libraries returned different pixels, so that slide's speedup is not like for like.

Close other heavy programs first: the timings are wall-clock.

## Troubleshooting

| Symptom | Fix |
|---|---|
| Build fails: `failed to find openslide via pkg-config` | Install OpenSlide and pkg-config (step 1). On Homebrew, check `pkg-config --modversion openslide`. |
| Build fails in `bindgen` / `libclang` | Install libclang (step 1). |
| `no slides found in slides` | Run `scripts/fetch-slides.sh`, or pass a folder that has slide files. |
| `cannot bind 127.0.0.1:3000: Address already in use` | Another Crabscope (or other app) is on port 3000. Stop it: `lsof -i :3000`. |
| `CRABSCOPE_CORS_ORIGINS: "*" is not an http(s) origin` | List exact origins such as `https://host:port`; wildcards are not allowed. |
| Tests fail with `CMU-1.svs missing` | Run `scripts/fetch-slides.sh`. |
| `bench-readers.sh` fails: `rustc 1.98.0 is not supported by ... wsi-rs` | Install Rust 1.99 and set `RUSTUP_TOOLCHAIN=1.99.0` (step 8). |

<br>
