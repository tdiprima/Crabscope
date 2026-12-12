use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use tower::ServiceExt;

const SLIDE: &str = "CMU-1-Small-Region";
// 2220 x 2967 px: ceil(log2(2967)) = 12, so DeepZoom levels are 0..=12.
const TOP: u32 = 12;

async fn get(uri: &str) -> (StatusCode, Vec<u8>) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("slides");
    let slides = crabscope::load_slides(&dir).expect("slides/ missing: run scripts/fetch-slides.sh");
    assert!(slides.contains_key(SLIDE), "{SLIDE}.svs missing: run scripts/fetch-slides.sh");
    let res = crabscope::app(slides)
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    (status, to_bytes(res.into_body(), usize::MAX).await.unwrap().to_vec())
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
