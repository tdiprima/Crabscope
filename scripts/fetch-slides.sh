#!/bin/sh
# Download the OpenSlide CMU test slides (CC0) into slides/.
# Skips files already downloaded; resumes partial downloads.
set -eu

BASE="https://openslide.cs.cmu.edu/download/openslide-testdata/Aperio"
DIR="$(cd "$(dirname "$0")/.." && pwd)/slides"
mkdir -p "$DIR"

for name in CMU-1-Small-Region.svs CMU-1.svs; do
    url="$BASE/$name"
    out="$DIR/$name"
    expected=$(curl -sfIL "$url" | tr -d '\r' | awk 'tolower($1)=="content-length:" {n=$2} END {print n}')
    if [ -f "$out" ] && [ "$(wc -c < "$out" | tr -d ' ')" = "$expected" ]; then
        echo "have $name"
        continue
    fi
    echo "fetching $name"
    curl -fL --retry 3 -C - -o "$out" "$url"
done
