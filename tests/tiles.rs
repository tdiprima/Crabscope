use axum::{
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use tower::ServiceExt;

const SLIDE: &str = "CMU-1-Small-Region";
// 2220 x 2967 px: ceil(log2(2967)) = 12, so DeepZoom levels are 0..=12.
const TOP: u32 = 12;

fn app() -> axum::Router {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
    let slides = crabscope::load_slides(&dir).expect("slides/ missing: run scripts/fetch-slides.sh");
    assert!(slides.contains_key(SLIDE), "{SLIDE}.svs missing: run scripts/fetch-slides.sh");
    crabscope::app(slides)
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
