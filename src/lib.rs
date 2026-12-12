//! Crabscope: a whole-slide image tile server speaking DeepZoom and IIIF Image API 3.0.

mod iiif;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use fast_image_resize::{ResizeOptions, Resizer};
use iiif::Area;
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use moka::sync::Cache;
use openslide_rs::{
    Address, DeepZoomGenerator, DeepZoomOptions, OpenSlide, Region, Size, TileInfo,
    errors::OpenSlideError,
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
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
/// Most pixels one IIIF request may read from a slide level (~96 MB of RGB).
/// Bigger requests read a coarser level instead, or get 400 if none is small enough.
const MAX_READ_PIXELS: f64 = 32.0 * 1024.0 * 1024.0;
// Tiles change only when the slide file changes, and the ETag tracks that.
// `private`: no login yet, so shared proxies must not keep copies.
const CACHE_CONTROL: &str = "private, max-age=86400";
const IIIF_JSON: &str = "application/ld+json;profile=\"http://iiif.io/api/image/3/context.json\"";
/// Percent-encode everything in a slide id except RFC 3986 unreserved characters.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

pub struct Slide {
    os: Arc<OpenSlide>,
    dz: DeepZoomGenerator<Arc<OpenSlide>>,
    /// File size and modification time; part of every tile ETag.
    version: String,
    /// Whole coarsest slide level, loaded on first use. See `overview`.
    overview: OnceLock<Option<RgbImage>>,
}

pub type Slides = Arc<BTreeMap<String, Arc<Slide>>>;

#[derive(Clone)]
struct AppState {
    slides: Slides,
    /// Encoded JPEGs keyed by `dz/...` or `iiif/...` canonical request.
    tiles: Cache<String, Bytes>,
    /// Origins allowed to read IIIF responses from browser scripts.
    cors: Arc<[String]>,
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

/// `cors_origins`: exact origins (e.g. `https://viewer.example.org`) allowed to
/// fetch IIIF responses cross-origin. Empty means same-origin only.
pub fn app(slides: Slides, cors_origins: Vec<String>) -> Router {
    let tiles = Cache::builder()
        .weigher(|_: &String, jpeg: &Bytes| u32::try_from(jpeg.len()).unwrap_or(u32::MAX))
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
        .route("/iiif/{id}/info.json", get(iiif_info))
        .route("/iiif/{id}/{region}/{size}/{rotation}/{quality}", get(iiif_image))
        .with_state(AppState { slides, tiles, cors: cors_origins.into() })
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
    let etag = format!("\"{}-dz-{level}-{col}-{row}\"", slide.version);
    let key = dz_key(id, level, col, row);
    serve(&state, &headers, key, etag, HeaderMap::new(), move || render_dz(&slide, level, col, row)).await
}

/// `GET /iiif/{id}/info.json`
async fn iiif_info(State(state): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let cors = cors_headers(&state, &headers);
    let Some(slide) = state.slides.get(&id) else {
        return (StatusCode::NOT_FOUND, cors).into_response();
    };
    // The id must be absolute; build it from Host, falling back if Host looks odd.
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b)))
        .unwrap_or("localhost");
    let base = format!("http://{host}/iiif/{}", utf8_percent_encode(&id, SEGMENT));
    let full = level0(slide);
    let body = iiif::info(&base, full.w, full.h, TILE_SIZE).to_string();
    (cors, [(header::CONTENT_TYPE, IIIF_JSON)], body).into_response()
}

/// `GET /iiif/{id}/{region}/{size}/{rotation}/{quality}.{format}`
async fn iiif_image(
    State(state): State<AppState>,
    Path((id, region, size, rotation, quality)): Path<(String, String, String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let cors = cors_headers(&state, &headers);
    let Some(slide) = state.slides.get(&id).cloned() else {
        return (StatusCode::NOT_FOUND, cors).into_response();
    };
    let full = level0(&slide);
    let bad = |what: &str| (StatusCode::BAD_REQUEST, cors.clone(), format!("unsupported {what}\n")).into_response();
    let Some(area) = iiif::region(&region, full.w, full.h) else { return bad("region") };
    let Some(out) = iiif::size(&size, area.w, area.h) else { return bad("size") };
    if !iiif::rendering(&rotation, &quality) {
        return bad("rotation, quality or format (only 0/default.jpg)");
    }
    let Some(level) = plan_level(&slide, area, out, MAX_READ_PIXELS) else { return bad("region: too large") };

    let canon = format!("{},{},{},{}/{},{}", area.x, area.y, area.w, area.h, out.0, out.1);
    let etag = format!("\"{}-iiif-{canon}\"", slide.version);
    let key = format!("iiif/{id}/{canon}");
    serve(&state, &headers, key, etag, cors, move || {
        read_area(&slide, area, level, out, true).map(|img| encode(&img))
    })
    .await
}

/// Answers a tile request from the cache, rendering on a miss. Handles ETags and
/// maps slide errors to status codes. `extra` headers go on every response.
async fn serve(
    state: &AppState,
    headers: &HeaderMap,
    key: String,
    etag: String,
    extra: HeaderMap,
    render: impl FnOnce() -> Result<Bytes, OpenSlideError> + Send + 'static,
) -> Response {
    let cache_headers = [(header::ETAG, etag.clone()), (header::CACHE_CONTROL, CACHE_CONTROL.into())];
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.as_bytes() == etag.as_bytes()) {
        return (StatusCode::NOT_MODIFIED, extra, cache_headers).into_response();
    }

    let start = Instant::now();
    let (result, source) = match state.tiles.get(&key) {
        Some(jpeg) => (Ok(jpeg), "hit"),
        None => {
            let (tiles, key) = (state.tiles.clone(), key.clone());
            // OpenSlide reads and JPEG encoding block, so keep them off the async workers.
            // try_get_with also makes concurrent requests for one tile render it once.
            let rendered = tokio::task::spawn_blocking(move || tiles.try_get_with(key, render))
                .await
                .expect("tile task panicked");
            (rendered, "miss")
        }
    };

    match result {
        Ok(jpeg) => {
            let ms = start.elapsed().as_secs_f64() * 1e3;
            println!("{key} {source} {ms:.1} ms");
            (extra, cache_headers, [(header::CONTENT_TYPE, "image/jpeg")], jpeg).into_response()
        }
        Err(e) => match *e {
            OpenSlideError::InvalidLevel { .. } | OpenSlideError::InvalidAddress { .. } => {
                (StatusCode::NOT_FOUND, extra).into_response()
            }
            _ => {
                eprintln!("{key} failed: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, extra).into_response()
            }
        },
    }
}

/// CORS headers for an allowlisted `Origin`; never a wildcard.
fn cors_headers(state: &AppState, headers: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    if state.cors.is_empty() {
        return out;
    }
    out.insert(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = headers.get(header::ORIGIN)
        && state.cors.iter().any(|o| o.as_bytes() == origin.as_bytes())
    {
        out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
    }
    out
}

fn dz_key(id: &str, level: u32, col: u32, row: u32) -> String {
    format!("dz/{id}/{level}/{col}_{row}")
}

fn level0(slide: &Slide) -> Size {
    slide.os.all_level_dimensions()[0]
}

/// Pre-renders the DeepZoom levels where the whole slide is one tile: the viewer asks
/// for several of them on first open. This also loads the overview up front.
fn warm(slides: &Slides, tiles: &Cache<String, Bytes>) {
    for (id, slide) in slides.iter() {
        let start = Instant::now();
        let single = (0..slide.dz.level_count())
            .filter(|&l| slide.dz.level_tiles()[l as usize] == Size { w: 1, h: 1 });
        let mut n = 0;
        for level in single {
            match render_dz(slide, level, 0, 0) {
                Ok(jpeg) => tiles.insert(dz_key(id, level, 0, 0), jpeg),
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
            if !overview_fits(slide) {
                return None;
            }
            let level = slide.os.level_count() - 1;
            let size = slide.os.all_level_dimensions()[level as usize];
            let region = Region { size, level, address: Address { x: 0, y: 0 } };
            slide.os.read_image_rgb(&region).inspect_err(|e| eprintln!("overview failed: {e}")).ok()
        })
        .as_ref()
}

fn overview_fits(slide: &Slide) -> bool {
    let size = *slide.os.all_level_dimensions().last().expect("slide has levels");
    u64::from(size.w) * u64::from(size.h) * 3 <= OVERVIEW_MAX_BYTES
}

/// Reads one DeepZoom tile and encodes it as JPEG.
fn render_dz(slide: &Slide, level: u32, col: u32, row: u32) -> Result<Bytes, OpenSlideError> {
    let (area, out) = dz_area(slide, level, Address { x: col, y: row })?;
    let slide_level = plan_level(slide, area, out, f64::INFINITY).expect("no read limit");
    read_area(slide, area, slide_level, out, true).map(|img| encode(&img))
}

/// The level-0 area a DeepZoom tile covers, and its output size.
fn dz_area(slide: &Slide, level: u32, at: Address) -> Result<(Area, (u32, u32)), OpenSlideError> {
    let TileInfo { region, size } = slide.dz.tile_info(level, at)?;
    let ds = slide.os.all_level_downsamples()[region.level as usize];
    let full = level0(slide);
    // Region address is in level-0 pixels; its size is in `region.level` pixels.
    let (x, y) = (region.address.x, region.address.y);
    let w = ((f64::from(region.size.w) * ds).round() as u32).clamp(1, full.w - x);
    let h = ((f64::from(region.size.h) * ds).round() as u32).clamp(1, full.h - y);
    Ok((Area { x, y, w, h }, (size.w, size.h)))
}

/// Picks the slide level to read `area` from for an `out`-sized result: the
/// coarsest level with enough detail, then coarser while the read exceeds
/// `max_pixels`. `None` if even the coarsest level is too big to read.
///
/// openslide-rs (and openslide-python) pick levels with an exact
/// `downsample <= wanted` test. Real slides report e.g. 4.0002 for a 4x level, so
/// they fall back to a finer level and read up to 16x the pixels; this allows 1%.
fn plan_level(slide: &Slide, area: Area, out: (u32, u32), max_pixels: f64) -> Option<usize> {
    let ds = slide.os.all_level_downsamples();
    let coarsest = ds.len() - 1;
    let wanted = (f64::from(area.w) / f64::from(out.0)).min(f64::from(area.h) / f64::from(out.1));
    let mut level = (0..ds.len()).rev().find(|&i| ds[i] <= wanted * 1.01).unwrap_or(0);
    loop {
        let pixels = f64::from(area.w) / ds[level] * f64::from(area.h) / ds[level];
        if pixels <= max_pixels || (level == coarsest && overview_fits(slide)) {
            return Some(level);
        }
        if level == coarsest {
            return None;
        }
        level += 1;
    }
}

/// Reads level-0 `area` from slide `level` and resizes it to `out`. Reads from
/// the coarsest level come from the in-memory overview when `use_overview`.
fn read_area(slide: &Slide, area: Area, level: usize, out: (u32, u32), use_overview: bool) -> Result<RgbImage, OpenSlideError> {
    let ds = slide.os.all_level_downsamples()[level];
    let coarsest = slide.os.level_count() as usize - 1;
    if use_overview && level == coarsest && let Some(ov) = overview(slide) {
        let (ow, oh) = (f64::from(ov.width()), f64::from(ov.height()));
        let (x, y) = ((f64::from(area.x) / ds).min(ow - 1.0), (f64::from(area.y) / ds).min(oh - 1.0));
        let w = (f64::from(area.w) / ds).min(ow - x);
        let h = (f64::from(area.h) / ds).min(oh - y);
        let mut img = RgbImage::new(out.0, out.1);
        Resizer::new()
            .resize(ov, &mut img, &ResizeOptions::new().crop(x, y, w, h))
            .expect("crop lies inside the overview");
        return Ok(img);
    }
    let dims = slide.os.all_level_dimensions()[level];
    let (lx, ly) = ((f64::from(area.x) / ds) as u32, (f64::from(area.y) / ds) as u32);
    let size = Size {
        w: ((f64::from(area.w) / ds).ceil() as u32).min(dims.w.saturating_sub(lx)).max(1),
        h: ((f64::from(area.h) / ds).ceil() as u32).min(dims.h.saturating_sub(ly)).max(1),
    };
    let region = Region { size, level: level as u32, address: Address { x: area.x, y: area.y } };
    Ok(fit(slide.os.read_image_rgb(&region)?, out))
}

/// Resizes with SIMD Lanczos3, the same filter openslide-rs and openslide-python use.
fn fit(img: RgbImage, out: (u32, u32)) -> RgbImage {
    if img.dimensions() == out {
        return img;
    }
    let mut resized = RgbImage::new(out.0, out.1);
    Resizer::new().resize(&img, &mut resized, None).expect("RGB8 to RGB8 resize cannot fail");
    resized
}

fn encode(img: &RgbImage) -> Bytes {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .encode_image(img)
        .expect("JPEG encode into a Vec cannot fail");
    jpeg.into()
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

    fn cmu1() -> (Slides, Arc<Slide>) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
        let slides = load_slides(&dir).unwrap();
        let Some(slide) = slides.get("CMU-1").cloned() else {
            panic!("CMU-1.svs missing: run scripts/fetch-slides.sh");
        };
        (slides, slide)
    }

    // CMU-1 levels have downsamples 1, 4.0002, 16.001. DeepZoom level 14 is 4x and
    // level 12 is 16x, so each should read one 256px tile from level 1 and level 2.
    #[test]
    fn picks_near_exact_coarser_level() {
        let (_, slide) = cmu1();
        for (level, want_level) in [(16, 0), (14, 1), (12, 2)] {
            let (area, out) = dz_area(&slide, level, Address { x: 3, y: 3 }).unwrap();
            let got = plan_level(&slide, area, out, f64::INFINITY).unwrap();
            let ds = slide.os.all_level_downsamples()[got];
            let read = ((f64::from(area.w) / ds).ceil(), (f64::from(area.h) / ds).ceil());
            assert_eq!((got, read), (want_level, (256.0, 256.0)), "dz level {level}");
        }
    }

    // A whole-slide IIIF request at 4096 px would read 11500 x 8228 from level 1;
    // the read limit moves it to level 2 (the overview).
    #[test]
    fn read_limit_steps_to_coarser_level() {
        let (_, slide) = cmu1();
        let full = level0(&slide);
        let area = Area { x: 0, y: 0, w: full.w, h: full.h };
        assert_eq!(plan_level(&slide, area, (4096, 2931), f64::INFINITY), Some(1));
        assert_eq!(plan_level(&slide, area, (4096, 2931), MAX_READ_PIXELS), Some(2));
    }

    // Tiles cut from the in-memory overview must match what OpenSlide reads directly.
    #[test]
    fn overview_crop_matches_openslide() {
        let (_, slide) = cmu1();
        // dz 12 is a 1:1 crop, dz 11 a 2x shrink, dz 9 a right-edge tile, dz 4 the whole slide.
        for (level, x, y) in [(12, 5, 5), (11, 5, 4), (9, 1, 0), (4, 0, 0)] {
            let (area, out) = dz_area(&slide, level, Address { x, y }).unwrap();
            let sl = plan_level(&slide, area, out, f64::INFINITY).unwrap();
            assert_eq!(sl, 2, "dz {level} reads the coarsest level");
            let a = read_area(&slide, area, sl, out, true).unwrap();
            let b = read_area(&slide, area, sl, out, false).unwrap();
            assert_eq!(a.dimensions(), b.dimensions(), "dz {level}");
            let diff: u64 = a.as_raw().iter().zip(b.as_raw()).map(|(p, q)| u64::from(p.abs_diff(*q))).sum();
            let mean = diff as f64 / a.as_raw().len() as f64;
            assert!(mean < 3.0, "dz {level}: mean pixel difference {mean:.2}");
        }
    }

    #[test]
    fn warm_fills_single_tile_levels() {
        let (slides, _) = cmu1();
        let tiles = Cache::new(1000);
        warm(&slides, &tiles);
        let key = |level| dz_key("CMU-1", level, 0, 0);
        assert!((0..=8).all(|l| tiles.get(&key(l)).is_some()), "levels 0-8 warmed");
        assert!(tiles.get(&key(9)).is_none(), "level 9 has 2 tiles; not warmed");
    }
}
