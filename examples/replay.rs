//! Replays a recorded viewer session against any DeepZoom server and reports
//! throughput and latency.
//!
//! cargo run --release --example replay -- <session.txt> <url-template> [concurrency] [passes]
//!
//! session.txt: one `{level}/{col}_{row}` per line (see README).
//! url-template: tile URL with `{tile}` in place of `{level}/{col}_{row}`, e.g.
//!   http://127.0.0.1:3000/slides/CMU-1_files/{tile}.jpeg
//! Pass 1 hits a cold server cache when the server was just started; later passes are warm.

use axum::{body::Bytes, http::Uri};
use http_body_util::{BodyExt, Empty};
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use std::{
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(session), Some(template)) = (args.first(), args.get(1)) else {
        eprintln!("usage: replay <session.txt> <url-template with {{tile}}> [concurrency=16] [passes=2]");
        return ExitCode::FAILURE;
    };
    let concurrency: usize = args.get(2).map_or(Ok(16), |s| s.parse()).expect("concurrency");
    let passes: usize = args.get(3).map_or(Ok(2), |s| s.parse()).expect("passes");
    assert!(template.contains("{tile}"), "url-template must contain {{tile}}");

    let text = std::fs::read_to_string(session).expect("read session file");
    let uris: Arc<Vec<Uri>> = Arc::new(
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|tile| template.replace("{tile}", tile).parse().expect("valid URL"))
            .collect(),
    );
    assert!(!uris.is_empty(), "session file has no tiles");
    let client = Client::builder(TokioExecutor::new()).build_http::<Empty<Bytes>>();

    println!("| pass | requests | errors | req/s | p50 ms | p99 ms | max ms |");
    println!("|---|---|---|---|---|---|---|");
    let mut failed = false;
    for pass in 1..=passes {
        let next = Arc::new(AtomicUsize::new(0));
        let start = Instant::now();
        let workers: Vec<_> = (0..concurrency)
            .map(|_| {
                let (client, uris, next) = (client.clone(), uris.clone(), next.clone());
                tokio::spawn(async move {
                    let (mut times, mut errors) = (Vec::new(), 0usize);
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(uri) = uris.get(i) else { break };
                        let t = Instant::now();
                        let ok = match client.get(uri.clone()).await {
                            Ok(res) => {
                                let status = res.status();
                                res.into_body().collect().await.is_ok() && status.is_success()
                            }
                            Err(_) => false,
                        };
                        times.push(t.elapsed());
                        errors += usize::from(!ok);
                    }
                    (times, errors)
                })
            })
            .collect();

        let (mut times, mut errors) = (Vec::<Duration>::new(), 0);
        for w in workers {
            let (t, e) = w.await.expect("worker panicked");
            times.extend(t);
            errors += e;
        }
        let wall = start.elapsed().as_secs_f64();
        times.sort();
        let ms = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize].as_secs_f64() * 1e3;
        println!(
            "| {pass} | {} | {errors} | {:.0} | {:.2} | {:.2} | {:.2} |",
            times.len(),
            times.len() as f64 / wall,
            ms(0.50),
            ms(0.99),
            ms(1.0)
        );
        failed |= errors > 0;
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
