use std::{path::PathBuf, process::ExitCode};

// No login yet: listen on loopback only, so slides are not exposed on the network.
const ADDR: &str = "127.0.0.1:3000";

#[tokio::main]
async fn main() -> ExitCode {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "slides".into()));
    let slides = match crabscope::load_slides(&dir) {
        Ok(s) if !s.is_empty() => s,
        Ok(_) => {
            eprintln!("no slides found in {}; run scripts/fetch-slides.sh", dir.display());
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("cannot read {}: {e}; run scripts/fetch-slides.sh", dir.display());
            return ExitCode::FAILURE;
        }
    };
    println!("slides: {}", slides.keys().cloned().collect::<Vec<_>>().join(", "));

    // Comma-separated exact origins allowed to use the IIIF API from browser scripts.
    let cors: Vec<String> = std::env::var("CRABSCOPE_CORS_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(|o| o.trim().trim_end_matches('/').to_string())
        .filter(|o| !o.is_empty())
        .collect();
    if let Some(bad) = cors.iter().find(|o| !(o.starts_with("http://") || o.starts_with("https://"))) {
        eprintln!("CRABSCOPE_CORS_ORIGINS: {bad:?} is not an http(s) origin; wildcards and null are not allowed");
        return ExitCode::FAILURE;
    }
    if !cors.is_empty() {
        println!("IIIF CORS origins: {}", cors.join(", "));
    }

    let listener = match tokio::net::TcpListener::bind(ADDR).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("cannot bind {ADDR}: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("open http://{ADDR}/");
    if let Err(e) = axum::serve(listener, crabscope::app(slides, cors)).await {
        eprintln!("server error: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
