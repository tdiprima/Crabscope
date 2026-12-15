# Reader shootout: full results

OpenSlide 4.0.1 (openslide-rs 3.0.0) against wsi-rs 0.9.2, run 2026-12-15 on an
Intel Core i9-9980HK with `scripts/bench-readers.sh`. Method and summary:
[TECHNICAL.md](../TECHNICAL.md#reader-shootout-openslide-against-wsi-rs).

Times are milliseconds per read (per open for `open`), fastest of 3 rounds.
Speedup is OpenSlide time divided by wsi-rs time: above 1 means wsi-rs is faster.
`failed` means the library could not open the slide. `Leica-1.scn` has only an
`open` row: the libraries report different level sizes, so its reads were skipped.

| slide | workload | OpenSlide ms | wsi-rs ms | wsi-rs speedup |
|---|---|---:|---:|---:|
| Aperio-CMU-1-JP2K-33005/CMU-1-JP2K-33005.svs | open | 11.87 | 10.41 | 1.14x |
| Aperio-CMU-1-JP2K-33005/CMU-1-JP2K-33005.svs | 256 px tiles, level 0, random | 9.15 | 3.95 | 2.32x |
| Aperio-CMU-1-JP2K-33005/CMU-1-JP2K-33005.svs | 256 px tiles, level 0, panning | 5.20 | 3.65 | 1.42x |
| Aperio-CMU-1-JP2K-33005/CMU-1-JP2K-33005.svs | 256 px tiles, middle level, random | 11.58 | 2.85 | 4.07x |
| Aperio-CMU-1-JP2K-33005/CMU-1-JP2K-33005.svs | 2048 px regions, level 0 | 280.52 | 51.84 | 5.41x |
| Aperio-CMU-1-JP2K-33005/CMU-1-JP2K-33005.svs | 256 px tiles, level 0, 8 threads | 1.42 | 4.54 | 0.31x |
| Aperio-CMU-1-JP2K-33005/CMU-1-JP2K-33005.svs | 256 px tiles, level 0, panning, 8 threads | 0.72 | 1.90 | 0.38x |
| Aperio-CMU-1/CMU-1.svs | open | 18.64 | 15.88 | 1.17x |
| Aperio-CMU-1/CMU-1.svs | 256 px tiles, level 0, random | 2.62 | 0.22 | 11.91x |
| Aperio-CMU-1/CMU-1.svs | 256 px tiles, level 0, panning | 2.60 | 0.15 | 17.81x |
| Aperio-CMU-1/CMU-1.svs | 256 px tiles, middle level, random | 7.61 | 0.25 | 29.97x |
| Aperio-CMU-1/CMU-1.svs | 2048 px regions, level 0 | 166.94 | 3.35 | 49.88x |
| Aperio-CMU-1/CMU-1.svs | 256 px tiles, level 0, 8 threads | 0.41 | 0.09 | 4.42x |
| Aperio-CMU-1/CMU-1.svs | 256 px tiles, level 0, panning, 8 threads | 0.40 | 0.06 | 6.27x |
| Aperio-JP2K-33003-1/JP2K-33003-1.svs | open | 9.39 | 9.59 | 0.98x |
| Aperio-JP2K-33003-1/JP2K-33003-1.svs | 256 px tiles, level 0, random | 5.75 | 5.07 | 1.14x |
| Aperio-JP2K-33003-1/JP2K-33003-1.svs | 256 px tiles, level 0, panning | 5.07 | 3.60 | 1.41x |
| Aperio-JP2K-33003-1/JP2K-33003-1.svs | 256 px tiles, middle level, random | 8.01 | 1.35 | 5.94x |
| Aperio-JP2K-33003-1/JP2K-33003-1.svs | 2048 px regions, level 0 | 317.02 | 26.95 | 11.76x |
| Aperio-JP2K-33003-1/JP2K-33003-1.svs | 256 px tiles, level 0, 8 threads | 0.81 | 1.48 | 0.55x |
| Aperio-JP2K-33003-1/JP2K-33003-1.svs | 256 px tiles, level 0, panning, 8 threads | 0.77 | 1.53 | 0.50x |
| DICOM-JP2K-33003-1/DCM_0.dcm | open | 2.01 | 4.69 | 0.43x |
| DICOM-JP2K-33003-1/DCM_0.dcm | 256 px tiles, level 0, random | 5.35 | 4.95 | 1.08x |
| DICOM-JP2K-33003-1/DCM_0.dcm | 256 px tiles, level 0, panning | 5.00 | 4.36 | 1.15x |
| DICOM-JP2K-33003-1/DCM_0.dcm | 256 px tiles, middle level, random | 7.66 | 1.62 | 4.73x |
| DICOM-JP2K-33003-1/DCM_0.dcm | 2048 px regions, level 0 | 315.36 | 53.01 | 5.95x |
| DICOM-JP2K-33003-1/DCM_0.dcm | 256 px tiles, level 0, 8 threads | 0.81 | 1.46 | 0.56x |
| DICOM-JP2K-33003-1/DCM_0.dcm | 256 px tiles, level 0, panning, 8 threads | 0.79 | 1.60 | 0.49x |
| Generic-TIFF-CMU-1/CMU-1.tiff | open | 2.51 | 0.94 | 2.66x |
| Generic-TIFF-CMU-1/CMU-1.tiff | 256 px tiles, level 0, random | 2.74 | 0.26 | 10.72x |
| Generic-TIFF-CMU-1/CMU-1.tiff | 256 px tiles, level 0, panning | 2.71 | 0.20 | 13.88x |
| Generic-TIFF-CMU-1/CMU-1.tiff | 256 px tiles, middle level, random | 6.67 | 0.05 | 138.03x |
| Generic-TIFF-CMU-1/CMU-1.tiff | 2048 px regions, level 0 | 161.75 | 3.75 | 43.08x |
| Generic-TIFF-CMU-1/CMU-1.tiff | 256 px tiles, level 0, 8 threads | 0.42 | 0.11 | 3.98x |
| Generic-TIFF-CMU-1/CMU-1.tiff | 256 px tiles, level 0, panning, 8 threads | 0.41 | 0.08 | 5.17x |
| Hamamatsu-CMU-1/CMU-1.ndpi | open | 3.26 | 1.14 | 2.86x |
| Hamamatsu-CMU-1/CMU-1.ndpi | 256 px tiles, level 0, random | 11.16 | 2.75 | 4.06x |
| Hamamatsu-CMU-1/CMU-1.ndpi | 256 px tiles, level 0, panning | 3.95 | 0.48 | 8.22x |
| Hamamatsu-CMU-1/CMU-1.ndpi | 256 px tiles, middle level, random | 1.49 | 0.17 | 8.54x |
| Hamamatsu-CMU-1/CMU-1.ndpi | 2048 px regions, level 0 | 159.87 | 16.57 | 9.65x |
| Hamamatsu-CMU-1/CMU-1.ndpi | 256 px tiles, level 0, 8 threads | 1.53 | 0.93 | 1.64x |
| Hamamatsu-CMU-1/CMU-1.ndpi | 256 px tiles, level 0, panning, 8 threads | 1.50 | 0.30 | 5.05x |
| Hamamatsu-CMU-2/CMU-2.ndpi | open | 12.92 | 2.09 | 6.19x |
| Hamamatsu-CMU-2/CMU-2.ndpi | 256 px tiles, level 0, random | 67.53 | 2.85 | 23.67x |
| Hamamatsu-CMU-2/CMU-2.ndpi | 256 px tiles, level 0, panning | 19.73 | 0.54 | 36.60x |
| Hamamatsu-CMU-2/CMU-2.ndpi | 256 px tiles, middle level, random | 1.99 | 0.18 | 10.87x |
| Hamamatsu-CMU-2/CMU-2.ndpi | 2048 px regions, level 0 | 401.25 | 23.13 | 17.34x |
| Hamamatsu-CMU-2/CMU-2.ndpi | 256 px tiles, level 0, 8 threads | 3.89 | 1.05 | 3.69x |
| Hamamatsu-CMU-2/CMU-2.ndpi | 256 px tiles, level 0, panning, 8 threads | 1.92 | 0.29 | 6.71x |
| Leica-Leica-1/Leica-1.scn | open | 1.56 | 1.50 | 1.04x |
| Mirax-CMU-1/CMU-1.mrxs | open | 39.49 | 22.90 | 1.72x |
| Mirax-CMU-1/CMU-1.mrxs | 256 px tiles, level 0, random | 0.92 | 0.51 | 1.80x |
| Mirax-CMU-1/CMU-1.mrxs | 256 px tiles, level 0, panning | 0.74 | 0.14 | 5.27x |
| Mirax-CMU-1/CMU-1.mrxs | 256 px tiles, middle level, random | 2.73 | 1.37 | 1.99x |
| Mirax-CMU-1/CMU-1.mrxs | 2048 px regions, level 0 | 27.51 | 12.09 | 2.27x |
| Mirax-CMU-1/CMU-1.mrxs | 256 px tiles, level 0, 8 threads | 0.15 | 0.26 | 0.59x |
| Mirax-CMU-1/CMU-1.mrxs | 256 px tiles, level 0, panning, 8 threads | 0.05 | 0.05 | 1.06x |
| Olympus-OS-2/OS-2.vsi | open | failed | 2.98 | - |
| Olympus-OS-2/OS-2.vsi | 256 px tiles, level 0, random | failed | 15.12 | - |
| Olympus-OS-2/OS-2.vsi | 256 px tiles, level 0, panning | failed | 4.93 | - |
| Olympus-OS-2/OS-2.vsi | 256 px tiles, middle level, random | failed | 2.19 | - |
| Olympus-OS-2/OS-2.vsi | 2048 px regions, level 0 | failed | 33.01 | - |
| Olympus-OS-2/OS-2.vsi | 256 px tiles, level 0, 8 threads | failed | 4.87 | - |
| Olympus-OS-2/OS-2.vsi | 256 px tiles, level 0, panning, 8 threads | failed | 2.04 | - |
| Philips-TIFF-Philips-1/Philips-1.tiff | open | 2.57 | 1.89 | 1.36x |
| Philips-TIFF-Philips-1/Philips-1.tiff | 256 px tiles, level 0, random | 3.73 | 1.41 | 2.64x |
| Philips-TIFF-Philips-1/Philips-1.tiff | 256 px tiles, level 0, panning | 2.62 | 0.45 | 5.82x |
| Philips-TIFF-Philips-1/Philips-1.tiff | 256 px tiles, middle level, random | 2.38 | 0.11 | 21.05x |
| Philips-TIFF-Philips-1/Philips-1.tiff | 2048 px regions, level 0 | 165.67 | 5.49 | 30.17x |
| Philips-TIFF-Philips-1/Philips-1.tiff | 256 px tiles, level 0, 8 threads | 0.60 | 0.56 | 1.07x |
| Philips-TIFF-Philips-1/Philips-1.tiff | 256 px tiles, level 0, panning, 8 threads | 0.51 | 0.25 | 2.02x |
| Trestle-CMU-1/CMU-1.tif | open | 5.08 | 3.58 | 1.42x |
| Trestle-CMU-1/CMU-1.tif | 256 px tiles, level 0, random | 5.70 | 1.35 | 4.23x |
| Trestle-CMU-1/CMU-1.tif | 256 px tiles, level 0, panning | 4.31 | 1.14 | 3.77x |
| Trestle-CMU-1/CMU-1.tif | 256 px tiles, middle level, random | 7.31 | 0.12 | 60.97x |
| Trestle-CMU-1/CMU-1.tif | 2048 px regions, level 0 | 222.16 | 55.57 | 4.00x |
| Trestle-CMU-1/CMU-1.tif | 256 px tiles, level 0, 8 threads | 0.76 | 0.69 | 1.10x |
| Trestle-CMU-1/CMU-1.tif | 256 px tiles, level 0, panning, 8 threads | 0.55 | 0.31 | 1.78x |
| Ventana-Ventana-1/Ventana-1.bif | open | failed | 12.62 | - |
| Ventana-Ventana-1/Ventana-1.bif | 256 px tiles, level 0, random | failed | 0.04 | - |
| Ventana-Ventana-1/Ventana-1.bif | 256 px tiles, level 0, panning | failed | 0.05 | - |
| Ventana-Ventana-1/Ventana-1.bif | 256 px tiles, middle level, random | failed | 0.05 | - |
| Ventana-Ventana-1/Ventana-1.bif | 2048 px regions, level 0 | failed | 1.03 | - |
| Ventana-Ventana-1/Ventana-1.bif | 256 px tiles, level 0, 8 threads | failed | 0.02 | - |
| Ventana-Ventana-1/Ventana-1.bif | 256 px tiles, level 0, panning, 8 threads | failed | 0.02 | - |
