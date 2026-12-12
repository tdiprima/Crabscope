//! Crabscope: a DeepZoom tile server for whole-slide images.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use fast_image_resize::{ResizeOptions, Resizer};
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use moka::sync::Cache;
use openslide_rs::{
    Address, DeepZoomGenerator, DeepZoomOptions, OpenSlide, Region, Size, TileInfo,
    errors::OpenSlideError,
};
use std::{
    collections::BTreeMap,
    path::Path as FsPath,
    sync::{Arc, OnceLock},
    time::{Instant, UNIX_EPOCH},
};

const TILE_SIZE: u32 = 256;
const JPEG_QUALITY: u8 = 80;
const CACHE_BYTES: u64 = 256 * 1024 * 1024;
const OVERVIEW_MAX_BYTES: u64 = 64 * 1024 * 1024;
// Tiles change only when the slide file changes, and the ETag tracks that.
// `private`: no login yet, so shared proxies must not keep copies.
const CACHE_CONTROL: &str = "private, max-age=86400";

pub struct Slide {
    os: Arc<OpenSlide>,
    dz: DeepZoomGenerator<Arc<OpenSlide>>,
    /// File size and modification time; part of every tile ETag.
    version: String,
    /// Whole coarsest slide level, loaded on first use. See `overview`.
    overview: OnceLock<Option<RgbImage>>,
}

pub type Slides = Arc<BTreeMap<String, Arc<Slide>>>;
type TileKey = (String, u32, u32, u32);

#[derive(Clone)]
struct AppState {
    slides: Slides,
    tiles: Cache<TileKey, Bytes>,
}

/// Opens every slide OpenSlide recognizes in `dir`, keyed by file stem.
/// Request ids are only ever looked up in this map, never turned into paths.
pub fn load_slides(dir: &FsPath) -> std::io::Result<Slides> {
    let mut slides = BTreeMap::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !path.is_file() || OpenSlide::detect_vendor(&path).is_err() {
            continue;
        }
        let meta = std::fs::metadata(&path)?;
        let mtime = meta.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let opened = OpenSlide::new(&path).map(Arc::new).and_then(|os| {
            let dz = DeepZoomGenerator::new(os.clone(), DeepZoomOptions::new(TILE_SIZE))?;
            let version = format!("{:x}-{mtime:x}", meta.len());
            Ok(Slide { os, dz, version, overview: OnceLock::new() })
        });
        match opened {
            Ok(slide) => {
                slides.insert(id.to_string(), Arc::new(slide));
            }
            Err(e) => eprintln!("skipping {id}: {e}"),
        }
    }
    Ok(Arc::new(slides))
}

pub fn app(slides: Slides) -> Router {
    let tiles = Cache::builder()
        .weigher(|_: &TileKey, jpeg: &Bytes| u32::try_from(jpeg.len()).unwrap_or(u32::MAX))
        .max_capacity(CACHE_BYTES)
        .build();
    let (warm_slides, warm_tiles) = (slides.clone(), tiles.clone());
    std::thread::spawn(move || warm(&warm_slides, &warm_tiles));
    Router::new()
        .route("/", get(index))
        .route("/openseadragon.min.js", get(osd_js))
        .route("/slides", get(list_slides))
        .route("/slides/{file}", get(dzi))
        .route("/slides/{dir}/{level}/{tile}", get(tile))
        .with_state(AppState { slides, tiles })
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn osd_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript")],
        include_str!("../static/openseadragon.min.js"),
    )
}

async fn list_slides(State(state): State<AppState>) -> Json<Vec<String>> {
    Json(state.slides.keys().cloned().collect())
}

/// `GET /slides/{id}.dzi`
async fn dzi(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let Some(slide) = file.strip_suffix(".dzi").and_then(|id| state.slides.get(id)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let full = slide.dz.level_dimensions().last().expect("DeepZoom has at least one level");
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Image xmlns="http://schemas.microsoft.com/deepzoom/2008" Format="jpeg" Overlap="0" TileSize="{TILE_SIZE}">
  <Size Width="{}" Height="{}"/>
</Image>
"#,
        full.w, full.h
    );
    ([(header::CONTENT_TYPE, "application/xml")], xml).into_response()
}

/// `GET /slides/{id}_files/{level}/{col}_{row}.jpeg`
async fn tile(
    State(state): State<AppState>,
    Path((dir, level, tile)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some((id, slide, level, col, row)) = parse_tile(&state.slides, &dir, &level, &tile) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = format!("\"{}-{level}-{col}-{row}\"", slide.version);
    let cache_headers = [(header::ETAG, etag.clone()), (header::CACHE_CONTROL, CACHE_CONTROL.into())];
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.as_bytes() == etag.as_bytes()) {
        return (StatusCode::NOT_MODIFIED, cache_headers).into_response();
    }

    let start = Instant::now();
    let key = (id.to_string(), level, col, row);
    let (result, source) = match state.tiles.get(&key) {
        Some(jpeg) => (Ok(jpeg), "hit"),
        None => {
            let tiles = state.tiles.clone();
            // OpenSlide reads and JPEG encoding block, so keep them off the async workers.
            // try_get_with also makes concurrent requests for one tile render it once.
            let rendered = tokio::task::spawn_blocking(move || {
                tiles.try_get_with(key, || render(&slide, level, col, row))
            })
            .await
            .expect("tile task panicked");
            (rendered, "miss")
        }
    };

    match result {
        Ok(jpeg) => {
            let ms = start.elapsed().as_secs_f64() * 1e3;
            println!("{id} {level}/{col}_{row} {source} {ms:.1} ms");
            (cache_headers, [(header::CONTENT_TYPE, "image/jpeg")], jpeg).into_response()
        }
        Err(e) => match *e {
            OpenSlideError::InvalidLevel { .. } | OpenSlideError::InvalidAddress { .. } => {
                StatusCode::NOT_FOUND.into_response()
            }
            _ => {
                eprintln!("{id} {level}/{col}_{row} failed: {e}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        },
    }
}

/// Pre-renders the DeepZoom levels where the whole slide is one tile: the viewer asks
/// for several of them on first open. This also loads the overview up front.
fn warm(slides: &Slides, tiles: &Cache<TileKey, Bytes>) {
    for (id, slide) in slides.iter() {
        let start = Instant::now();
        let single = (0..slide.dz.level_count())
            .filter(|&l| slide.dz.level_tiles()[l as usize] == Size { w: 1, h: 1 });
        let mut n = 0;
        for level in single {
            match render(slide, level, 0, 0) {
                Ok(jpeg) => tiles.insert((id.clone(), level, 0, 0), jpeg),
                Err(e) => eprintln!("{id} warm-up failed: {e}"),
            }
            n += 1;
        }
        let ms = start.elapsed().as_secs_f64() * 1e3;
        println!("{id} warmed {n} tiles in {ms:.0} ms");
    }
}

/// The whole coarsest slide level as one image, or `None` if it is too big.
/// Every DeepZoom level coarser than that slide level reads a large chunk of it
/// (100-200 ms per tile through OpenSlide on CMU-1); cropping from memory takes ~1 ms.
// shortcut: slides whose coarsest level is over OVERVIEW_MAX_BYTES (rare, single-level
// scans) still read from OpenSlide; build a halved in-memory pyramid if those matter.
fn overview(slide: &Slide) -> Option<&RgbImage> {
    slide
        .overview
        .get_or_init(|| {
            let level = slide.os.level_count() - 1;
            let size = slide.os.all_level_dimensions()[level as usize];
            if u64::from(size.w) * u64::from(size.h) * 3 > OVERVIEW_MAX_BYTES {
                return None;
            }
            let region = Region { size, level, address: Address { x: 0, y: 0 } };
            slide.os.read_image_rgb(&region).inspect_err(|e| eprintln!("overview failed: {e}")).ok()
        })
        .as_ref()
}

/// Reads one DeepZoom tile and encodes it as JPEG.
fn render(slide: &Slide, level: u32, col: u32, row: u32) -> Result<Bytes, OpenSlideError> {
    read_tile(slide, level, Address { x: col, y: row }, true).map(|img| encode(&img))
}

fn read_tile(slide: &Slide, level: u32, at: Address, use_overview: bool) -> Result<RgbImage, OpenSlideError> {
    let TileInfo { region, size } = slide.dz.tile_info(level, at)?;
    let region = coarsest_region(slide, level, region);
    let coarsest = slide.os.level_count() - 1;
    if use_overview && region.level == coarsest && let Some(ov) = overview(slide) {
        // Region address is in level-0 pixels; crop the same area from the overview.
        let ds = slide.os.all_level_downsamples()[coarsest as usize];
        let (x, y) = (f64::from(region.address.x) / ds, f64::from(region.address.y) / ds);
        let w = f64::from(region.size.w).min(f64::from(ov.width()) - x);
        let h = f64::from(region.size.h).min(f64::from(ov.height()) - y);
        let mut out = RgbImage::new(size.w, size.h);
        Resizer::new()
            .resize(ov, &mut out, &ResizeOptions::new().crop(x, y, w, h))
            .expect("crop lies inside the overview");
        return Ok(out);
    }
    let img = slide.os.read_image_rgb(&region)?;
    if img.dimensions() == (size.w, size.h) {
        return Ok(img);
    }
    Ok(fit(&img, size))
}

/// Resizes with SIMD Lanczos3, the same filter openslide-rs and openslide-python use.
fn fit(img: &RgbImage, size: Size) -> RgbImage {
    if img.dimensions() == (size.w, size.h) {
        return img.clone();
    }
    let mut out = RgbImage::new(size.w, size.h);
    Resizer::new().resize(img, &mut out, None).expect("RGB8 to RGB8 resize cannot fail");
    out
}

fn encode(img: &RgbImage) -> Bytes {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .encode_image(img)
        .expect("JPEG encode into a Vec cannot fail");
    jpeg.into()
}

/// openslide-rs picks the slide level with an exact `downsample <= wanted` test. Real
/// slides report e.g. 4.0002 for a 4x level, so it falls back to a finer level and reads
/// up to 16x the pixels. Re-pick with a 1% tolerance and shrink the read to match.
fn coarsest_region(slide: &Slide, level: u32, mut region: openslide_rs::Region) -> openslide_rs::Region {
    let ds = slide.os.all_level_downsamples();
    let wanted = 2f64.powi((slide.dz.level_count() - 1 - level) as i32);
    let Some(best) = (0..ds.len()).rev().find(|&i| ds[i] <= wanted * 1.01) else {
        return region;
    };
    if best as u32 <= region.level {
        return region;
    }
    let scale = ds[region.level as usize] / ds[best];
    let dims = slide.os.all_level_dimensions()[best];
    // Region address is in level-0 pixels; clip the size to the new level's edge.
    let x = (f64::from(region.address.x) / ds[best]) as u32;
    let y = (f64::from(region.address.y) / ds[best]) as u32;
    region.size = Size {
        w: ((f64::from(region.size.w) * scale).ceil() as u32).min(dims.w.saturating_sub(x)).max(1),
        h: ((f64::from(region.size.h) * scale).ceil() as u32).min(dims.h.saturating_sub(y)).max(1),
    };
    region.level = best as u32;
    region
}

/// Splits the tile URL into a known slide and unsigned level/col/row.
/// Bounds are checked by the DeepZoom generator.
fn parse_tile<'a>(
    slides: &'a Slides,
    dir: &str,
    level: &str,
    tile: &str,
) -> Option<(&'a str, Arc<Slide>, u32, u32, u32)> {
    let (id, slide) = slides.get_key_value(dir.strip_suffix("_files")?)?;
    let (col, row) = tile.strip_suffix(".jpeg")?.split_once('_')?;
    Some((id, slide.clone(), level.parse().ok()?, col.parse().ok()?, row.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    // CMU-1 levels have downsamples 1, 4.0002, 16.001. DeepZoom level 14 is 4x and
    // level 12 is 16x, so each should read one 256px tile from level 1 and level 2.
    #[test]
    fn picks_near_exact_coarser_level() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
        let slides = load_slides(&dir).unwrap();
        let Some(slide) = slides.get("CMU-1") else {
            panic!("CMU-1.svs missing: run scripts/fetch-slides.sh");
        };
        for (level, want_level) in [(16, 0), (14, 1), (12, 2)] {
            let info = slide.dz.tile_info(level, Address { x: 3, y: 3 }).unwrap();
            let r = coarsest_region(slide, level, info.region);
            assert_eq!((r.level, r.size.w, r.size.h), (want_level, 256, 256), "dz level {level}");
        }
    }

    // Tiles cut from the in-memory overview must match what OpenSlide reads directly.
    #[test]
    fn overview_crop_matches_openslide() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
        let slides = load_slides(&dir).unwrap();
        let slide = &slides["CMU-1"];
        // dz 12 is a 1:1 crop, dz 11 a 2x shrink, dz 9 a right-edge tile, dz 4 the whole slide.
        for (level, x, y) in [(12, 5, 5), (11, 5, 4), (9, 1, 0), (4, 0, 0)] {
            let at = Address { x, y };
            let a = read_tile(slide, level, at, true).unwrap();
            let b = read_tile(slide, level, at, false).unwrap();
            assert_eq!(a.dimensions(), b.dimensions(), "dz {level}");
            let diff: u64 = a.as_raw().iter().zip(b.as_raw()).map(|(p, q)| u64::from(p.abs_diff(*q))).sum();
            let mean = diff as f64 / a.as_raw().len() as f64;
            assert!(mean < 3.0, "dz {level}: mean pixel difference {mean:.2}");
        }
    }

    #[test]
    fn warm_fills_single_tile_levels() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
        let slides = load_slides(&dir).unwrap();
        let tiles = Cache::new(1000);
        warm(&slides, &tiles);
        let key = |level| ("CMU-1".to_string(), level, 0, 0);
        assert!((0..=8).all(|l| tiles.get(&key(l)).is_some()), "levels 0-8 warmed");
        assert!(tiles.get(&key(9)).is_none(), "level 9 has 2 tiles; not warmed");
    }
}
