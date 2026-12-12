//! Crabscope: a DeepZoom tile server for whole-slide images.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType};
use moka::sync::Cache;
use openslide_rs::{
    Address, DeepZoomGenerator, DeepZoomOptions, OpenSlide, Size, TileInfo,
    errors::OpenSlideError,
};
use std::{
    collections::BTreeMap,
    path::Path as FsPath,
    sync::Arc,
    time::{Instant, UNIX_EPOCH},
};

const TILE_SIZE: u32 = 256;
const JPEG_QUALITY: u8 = 80;
const CACHE_BYTES: u64 = 256 * 1024 * 1024;
// Tiles change only when the slide file changes, and the ETag tracks that.
// `private`: no login yet, so shared proxies must not keep copies.
const CACHE_CONTROL: &str = "private, max-age=86400";

pub struct Slide {
    os: Arc<OpenSlide>,
    dz: DeepZoomGenerator<Arc<OpenSlide>>,
    /// File size and modification time; part of every tile ETag.
    version: String,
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
            Ok(Slide { os, dz, version: format!("{:x}-{mtime:x}", meta.len()) })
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

/// Pre-renders the DeepZoom levels where the whole slide is one tile. Each of those
/// reads the entire coarsest slide level (~250 ms on CMU-1), and the viewer asks for
/// several on first open, so read it once here and shrink it for every such level.
fn warm(slides: &Slides, tiles: &Cache<TileKey, Bytes>) {
    for (id, slide) in slides.iter() {
        let start = Instant::now();
        let single: Vec<u32> = (0..slide.dz.level_count())
            .filter(|&l| slide.dz.level_tiles()[l as usize] == Size { w: 1, h: 1 })
            .collect();
        let Some(&top) = single.last() else { continue };
        let read = slide.dz.tile_info(top, Address { x: 0, y: 0 }).and_then(|info| {
            slide.os.read_image_rgb(&coarsest_region(slide, top, info.region))
        });
        let full = match read {
            Ok(img) => img,
            Err(e) => {
                eprintln!("{id} warm-up failed: {e}");
                continue;
            }
        };
        for &level in &single {
            let size = slide.dz.level_dimensions()[level as usize];
            tiles.insert((id.clone(), level, 0, 0), encode(fit(full.clone(), size)));
        }
        let ms = start.elapsed().as_secs_f64() * 1e3;
        println!("{id} warmed {} tiles in {ms:.0} ms", single.len());
    }
}

/// Reads one DeepZoom tile and encodes it as JPEG.
fn render(slide: &Slide, level: u32, col: u32, row: u32) -> Result<Bytes, OpenSlideError> {
    let TileInfo { region, size } = slide.dz.tile_info(level, Address { x: col, y: row })?;
    let region = coarsest_region(slide, level, region);
    Ok(encode(fit(slide.os.read_image_rgb(&region)?, size)))
}

fn fit(img: image::RgbImage, size: Size) -> image::RgbImage {
    if img.dimensions() == (size.w, size.h) {
        return img;
    }
    image::imageops::resize(&img, size.w, size.h, FilterType::Triangle)
}

fn encode(img: image::RgbImage) -> Bytes {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .encode_image(&img)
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

    // Warm-up shortcut must serve the same bytes the normal path would render.
    #[test]
    fn warmed_tiles_match_rendered() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
        let slides = load_slides(&dir).unwrap();
        let tiles = Cache::new(1000);
        warm(&slides, &tiles);
        let slide = &slides["CMU-1"];
        for level in [0, 4, 8] {
            let warmed = tiles.get(&("CMU-1".to_string(), level, 0, 0)).expect("tile warmed");
            assert_eq!(warmed, render(slide, level, 0, 0).unwrap(), "dz level {level}");
        }
        assert!(tiles.get(&("CMU-1".to_string(), 9, 0, 0)).is_none(), "only 1-tile levels");
    }
}
