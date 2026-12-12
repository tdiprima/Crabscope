//! Crabscope: a DeepZoom tile server for whole-slide images.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use image::codecs::jpeg::JpegEncoder;
use openslide_rs::{
    Address, DeepZoomGenerator, DeepZoomOptions, OpenSlide, errors::OpenSlideError,
};
use std::{collections::BTreeMap, path::Path as FsPath, sync::Arc, time::Instant};

const TILE_SIZE: u32 = 256;
const JPEG_QUALITY: u8 = 80;

type Dz = Arc<DeepZoomGenerator<OpenSlide>>;
type Slides = Arc<BTreeMap<String, Dz>>;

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
        let opened = OpenSlide::new(&path)
            .and_then(|s| DeepZoomGenerator::new(s, DeepZoomOptions::new(TILE_SIZE)));
        match opened {
            Ok(dz) => {
                slides.insert(id.to_string(), Arc::new(dz));
            }
            Err(e) => eprintln!("skipping {id}: {e}"),
        }
    }
    Ok(Arc::new(slides))
}

pub fn app(slides: Slides) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/openseadragon.min.js", get(osd_js))
        .route("/slides", get(list_slides))
        .route("/slides/{file}", get(dzi))
        .route("/slides/{dir}/{level}/{tile}", get(tile))
        .with_state(slides)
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

async fn list_slides(State(slides): State<Slides>) -> Json<Vec<String>> {
    Json(slides.keys().cloned().collect())
}

/// `GET /slides/{id}.dzi`
async fn dzi(State(slides): State<Slides>, Path(file): Path<String>) -> Response {
    let Some(dz) = file.strip_suffix(".dzi").and_then(|id| slides.get(id)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let full = dz.level_dimensions().last().expect("DeepZoom has at least one level");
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
    State(slides): State<Slides>,
    Path((dir, level, tile)): Path<(String, String, String)>,
) -> Response {
    let Some((id, dz, level, col, row)) = parse_tile(&slides, &dir, &level, &tile) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let start = Instant::now();
    // OpenSlide reads and JPEG encoding block, so keep them off the async workers.
    let result = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, OpenSlideError> {
        let img = dz.tile_rgb(level, Address { x: col, y: row })?;
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
            .encode_image(&img)
            .expect("JPEG encode into a Vec cannot fail");
        Ok(jpeg)
    })
    .await
    .expect("tile task panicked");

    match result {
        Ok(jpeg) => {
            println!("{id} {level}/{col}_{row} {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
            ([(header::CONTENT_TYPE, "image/jpeg")], jpeg).into_response()
        }
        Err(OpenSlideError::InvalidLevel { .. } | OpenSlideError::InvalidAddress { .. }) => {
            StatusCode::NOT_FOUND.into_response()
        }
        Err(e) => {
            eprintln!("{id} {level}/{col}_{row} failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Splits the tile URL into a known slide and unsigned level/col/row.
/// Bounds are checked by the DeepZoom generator.
fn parse_tile<'a>(
    slides: &'a Slides,
    dir: &str,
    level: &str,
    tile: &str,
) -> Option<(&'a str, Dz, u32, u32, u32)> {
    let (id, dz) = slides.get_key_value(dir.strip_suffix("_files")?)?;
    let (col, row) = tile.strip_suffix(".jpeg")?.split_once('_')?;
    Some((id, dz.clone(), level.parse().ok()?, col.parse().ok()?, row.parse().ok()?))
}
