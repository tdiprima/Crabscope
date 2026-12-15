#!/bin/sh
# Time OpenSlide against wsi-rs on every slide in bench/slides (see bench/readers).
# Prints a markdown table; level lists and the pixel comparison go to stderr.
# Needs Rust 1.99+ (wsi-rs) and scripts/fetch-bench-slides.sh run first.
set -eu

cd "$(dirname "$0")/../bench"
cargo build --release --manifest-path readers/Cargo.toml

# One file opens each slide: the first match of the first extension that has any.
set --
for dir in slides/*/; do
    for ext in svs ndpi vsi scn bif mrxs tiff tif dcm; do
        file=$(find "$dir" -maxdepth 2 -name "*.$ext" | sort | head -1)
        [ -n "$file" ] && { set -- "$@" "$file"; break; }
    done
done
exec readers/target/release/readers "$@"
