use axum::{
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use tower::ServiceExt;

const SLIDE: &str = "CMU-1-Small-Region";
// 2220 x 2967 px: ceil(log2(2967)) = 12, so DeepZoom levels are 0..=12.
const TOP: u32 = 12;

const ALLOWED: &str = "https://viewer.example.org";

/// One app for all tests: building it opens the slides and starts a warm-up thread.
fn app() -> axum::Router {
    static APP: std::sync::OnceLock<axum::Router> = std::sync::OnceLock::new();
    APP.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
        let slides = crabscope::load_slides(&dir).expect("slides/ missing: run scripts/fetch-slides.sh");
        assert!(slides.contains_key(SLIDE), "{SLIDE}.svs missing: run scripts/fetch-slides.sh");
        crabscope::app(slides, vec![ALLOWED.to_string()])
    })
    .clone()
}

fn jpeg_size(body: &[u8]) -> (u32, u32) {
    let img = image::load_from_memory_with_format(body, image::ImageFormat::Jpeg).unwrap();
    (img.width(), img.height())
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let res = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    (parts.status, parts.headers, to_bytes(body, usize::MAX).await.unwrap().to_vec())
}

async fn get(uri: &str) -> (StatusCode, Vec<u8>) {
    let (status, _, body) = send(&app(), Request::get(uri).body(Body::empty()).unwrap()).await;
    (status, body)
}

#[tokio::test]
async fn cached_tile_and_etag() {
    let app = app();
    let uri = format!("/slides/{SLIDE}_files/{TOP}/1_1.jpeg");
    let (status, headers, first) = send(&app, Request::get(&uri).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "private, max-age=86400");
    let etag = headers[header::ETAG].clone();

    // Second request comes from the cache and must be byte-identical.
    let (status, _, second) = send(&app, Request::get(&uri).body(Body::empty()).unwrap()).await;
    assert_eq!((status, &second), (StatusCode::OK, &first));

    let conditional = |tag| Request::get(&uri).header(header::IF_NONE_MATCH, tag).body(Body::empty()).unwrap();
    let (status, headers, body) = send(&app, conditional(etag.clone())).await;
    assert_eq!((status, body.len()), (StatusCode::NOT_MODIFIED, 0));
    assert_eq!(headers[header::ETAG], etag);
    let (status, _, _) = send(&app, conditional("\"stale\"".parse().unwrap())).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn valid_tile_is_256_jpeg() {
    let (status, body) = get(&format!("/slides/{SLIDE}_files/{TOP}/0_0.jpeg")).await;
    assert_eq!(status, StatusCode::OK);
    let img = image::load_from_memory_with_format(&body, image::ImageFormat::Jpeg).unwrap();
    assert_eq!((img.width(), img.height()), (256, 256));
}

#[tokio::test]
async fn dzi_has_full_size() {
    let (status, body) = get(&format!("/slides/{SLIDE}.dzi")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8(body).unwrap().contains(r#"Width="2220" Height="2967""#));
}

#[tokio::test]
async fn bad_requests_are_404() {
    for uri in [
        "/slides/nope.dzi".to_string(),
        "/slides/nope_files/0/0_0.jpeg".to_string(),
        "/slides/..%2Fslides%2FCMU-1.dzi".to_string(),
        format!("/slides/{SLIDE}_files/{TOP}/999_999.jpeg"),
        format!("/slides/{SLIDE}_files/99/0_0.jpeg"),
        format!("/slides/{SLIDE}_files/{TOP}/-1_0.jpeg"),
        format!("/slides/{SLIDE}_files/{TOP}/a_b.jpeg"),
    ] {
        assert_eq!(get(&uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn iiif_info_json() {
    let req = Request::get(format!("/iiif/{SLIDE}/info.json")).header(header::HOST, "slides.test:3000");
    let (status, headers, body) = send(&app(), req.body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("application/ld+json"));
    let info: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(info["id"], format!("http://slides.test:3000/iiif/{SLIDE}"));
    assert_eq!((info["width"].as_u64(), info["height"].as_u64()), (Some(2220), Some(2967)));
    assert_eq!(info["type"], "ImageService3");
    assert_eq!(info["tiles"][0]["width"], 256);
}

#[tokio::test]
async fn iiif_images() {
    for (path, want) in [
        ("0,0,512,512/256,/0/default.jpg", (256, 256)),
        ("0,0,256,256/max/0/default.jpg", (256, 256)),
        ("2048,2048,512,512/,256/0/color.jpg", (86, 256)), // cropped to 172 x 512 at the right edge
        ("full/max/0/default.jpg", (2220, 2967)),
        ("full/!300,300/0/default.jpg", (224, 300)),
        ("square/pct:10/0/default.jpg", (222, 222)),
        ("pct:0,0,50,50/^2000,/0/default.jpg", (2000, 2674)),
    ] {
        let (status, body) = get(&format!("/iiif/{SLIDE}/{path}")).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(jpeg_size(&body), want, "{path}");
    }
}

#[tokio::test]
async fn iiif_errors() {
    assert_eq!(get("/iiif/nope/info.json").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/iiif/nope/full/max/0/default.jpg").await.0, StatusCode::NOT_FOUND);
    for path in [
        "5000,0,10,10/max/0/default.jpg",    // region outside the image
        "0,0,100,100/200,/0/default.jpg",    // upscale without ^
        "full/5000,/0/default.jpg",          // over maxWidth
        "full/max/90/default.jpg",           // rotation
        "full/max/0/gray.jpg",               // quality
        "full/max/0/default.png",            // format
        "a,b,c,d/max/0/default.jpg",
    ] {
        assert_eq!(get(&format!("/iiif/{SLIDE}/{path}")).await.0, StatusCode::BAD_REQUEST, "{path}");
    }
}

#[tokio::test]
async fn iiif_cache_and_cors() {
    let app = app();
    let uri = format!("/iiif/{SLIDE}/0,0,512,512/256,/0/default.jpg");
    let req = |origin: &str| Request::get(&uri).header(header::ORIGIN, origin).body(Body::empty()).unwrap();
    let (status, headers, first) = send(&app, req(ALLOWED)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], ALLOWED);
    assert_eq!(headers[header::VARY], "Origin");

    let (_, headers, second) = send(&app, req("https://evil.example")).await;
    assert_eq!(second, first, "served from cache");
    assert!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none(), "origin not allowlisted");

    let etag = headers[header::ETAG].clone();
    let conditional = Request::get(&uri).header(header::IF_NONE_MATCH, etag).body(Body::empty()).unwrap();
    assert_eq!(send(&app, conditional).await.0, StatusCode::NOT_MODIFIED);
}
