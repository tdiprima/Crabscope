#!/bin/sh
# Download the OpenSlide public test slides (CC0) used by bench/readers into
# bench/slides/, one directory per slide. Skips slides already there (~2.9 GB in all).
set -eu

BASE="https://openslide.cs.cmu.edu/download/openslide-testdata"
DIR="$(cd "$(dirname "$0")/.." && pwd)/bench/slides"

for rel in \
    Aperio/CMU-1.svs Aperio/CMU-1-JP2K-33005.svs Aperio/JP2K-33003-1.svs \
    Hamamatsu/CMU-1.ndpi Hamamatsu/CMU-2.ndpi \
    Olympus/OS-2.zip \
    Leica/Leica-1.scn Philips-TIFF/Philips-1.tiff Generic-TIFF/CMU-1.tiff \
    Ventana/Ventana-1.bif Mirax/CMU-1.zip Trestle/CMU-1.zip DICOM/JP2K-33003-1.zip
do
    name=$(echo "$rel" | tr / - | sed 's/\.[a-z]*$//')
    out="$DIR/$name"
    if [ -f "$out/.done" ]; then
        echo "have $name"
        continue
    fi
    echo "fetching $rel"
    mkdir -p "$out"
    file="$out/$(basename "$rel")"
    curl -fL --retry 3 -C - -o "$file" "$BASE/$rel"
    case "$file" in
        *.zip) unzip -q -o "$file" -d "$out" && rm "$file" ;;
    esac
    touch "$out/.done"
done
