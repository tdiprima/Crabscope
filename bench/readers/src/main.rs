//! Times the same region reads through OpenSlide and wsi-rs, one slide per argument.
//! Prints markdown table rows: slide | workload | OpenSlide ms | wsi-rs ms | speedup.
//!
//! Reads mirror Crabscope's render path: a level-pixel rectangle decoded to RGB8.
//! Every round opens fresh handles, so each library's tile cache starts empty; rounds
//! alternate between the libraries and the fastest round counts (file cache warm).

use openslide_rs::{Address, OpenSlide, Region, Size};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use wsi_rs::{RegionRequest, Slide};

const ROUNDS: usize = 3;
const TILE: u32 = 256;
const THREADS: usize = 8;

type Dims = (u64, u64);
/// One read: level dimensions (names the level), then x, y, w, h in that level's pixels.
type Read = (Dims, u64, u64, u32, u32);

trait Reader: Sync + Sized {
    const NAME: &'static str;
    fn open(path: &str) -> Result<Self, String>;
    fn levels(&self) -> Vec<Dims>;
    fn read(&self, r: Read) -> Result<Vec<u8>, String>;
    /// Only wsi-rs has scenes.
    fn set_scene(&mut self, _scene: usize) {}
}

impl Reader for OpenSlide {
    const NAME: &'static str = "OpenSlide";
    fn open(path: &str) -> Result<Self, String> {
        OpenSlide::new(path).map_err(|e| e.to_string())
    }
    fn levels(&self) -> Vec<Dims> {
        self.all_level_dimensions().iter().map(|s| (u64::from(s.w), u64::from(s.h))).collect()
    }
    fn read(&self, (dims, x, y, w, h): Read) -> Result<Vec<u8>, String> {
        let levels = self.levels();
        let level = levels.iter().position(|&d| d == dims).ok_or("no such level")?;
        // OpenSlide addresses are level-0 pixels.
        let scale = levels[0].0 as f64 / dims.0 as f64;
        let address = Address { x: (x as f64 * scale).round() as u32, y: (y as f64 * scale).round() as u32 };
        let region = Region { address, level: level as u32, size: Size { w, h } };
        self.read_image_rgb(&region).map(|img| img.into_raw()).map_err(|e| e.to_string())
    }
}

/// A wsi-rs slide plus the scene whose pyramid is benchmarked.
struct Wsi(Slide, usize);

impl Reader for Wsi {
    const NAME: &'static str = "wsi-rs";
    fn open(path: &str) -> Result<Self, String> {
        Slide::open(path).map(|s| Wsi(s, 0)).map_err(|e| e.to_string())
    }
    fn set_scene(&mut self, scene: usize) {
        self.1 = scene;
    }
    fn levels(&self) -> Vec<Dims> {
        self.0.dataset().scenes[self.1].series[0].levels.iter().map(|l| l.dimensions).collect()
    }
    fn read(&self, (dims, x, y, w, h): Read) -> Result<Vec<u8>, String> {
        let level = self.levels().iter().position(|&d| d == dims).ok_or("no such level")?;
        let req = RegionRequest::new(self.1, 0usize, level as u32, (x as i64, y as i64), (w, h));
        let tile = self.0.read_region(&req).map_err(|e| e.to_string())?;
        tile.into_rgb().map(|img| img.into_raw()).map_err(|e| e.to_string())
    }
}

/// Opens a fresh handle and runs `reads` on `threads` threads. Returns seconds of wall time.
fn run<R: Reader>(path: &str, scene: usize, reads: &[Read], threads: usize) -> Result<f64, String> {
    let reader = with_scene(R::open(path)?, scene);
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    while let Some(&r) = reads.get(next.fetch_add(1, Ordering::Relaxed)) {
                        std::hint::black_box(reader.read(r)?);
                    }
                    Ok(())
                })
            })
            .collect();
        workers.into_iter().try_for_each(|w| w.join().expect("reader thread panicked"))
    })
    .map(|()| start.elapsed().as_secs_f64())
}

fn with_scene<R: Reader>(mut reader: R, scene: usize) -> R {
    reader.set_scene(scene);
    reader
}

/// Fastest of ROUNDS, alternating libraries. `None` for a library that failed.
fn race(path: &str, scene: usize, reads: &[Read], threads: usize) -> (Option<f64>, Option<f64>) {
    let (mut os, mut wsi) = (Vec::new(), Vec::new());
    for _ in 0..ROUNDS {
        os.push(run::<OpenSlide>(path, 0, reads, threads));
        wsi.push(run::<Wsi>(path, scene, reads, threads));
    }
    let best = |runs: Vec<Result<f64, String>>, name| match runs.into_iter().collect::<Result<Vec<_>, _>>() {
        Ok(secs) => secs.into_iter().reduce(f64::min),
        Err(e) => {
            eprintln!("  {name} failed: {e}");
            None
        }
    };
    (best(os, OpenSlide::NAME), best(wsi, Wsi::NAME))
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        // xorshift64; plenty for picking tiles.
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

/// `n` grid-aligned `size` px reads from the middle 60% of a level, where the tissue usually is.
fn random_reads(dims: Dims, size: u32, n: usize, seed: u64) -> Vec<Read> {
    let mut rng = Rng(seed);
    let s = u64::from(size);
    let span = |d: u64| ((d * 2 / 10) / s, ((d * 6 / 10) / s).max(1));
    let ((cx, nx), (cy, ny)) = (span(dims.0), span(dims.1));
    (0..n)
        .map(|_| {
            let (x, y) = ((cx + rng.below(nx)) * s, (cy + rng.below(ny)) * s);
            (dims, x, y, size.min((dims.0 - x) as u32), size.min((dims.1 - y) as u32))
        })
        .collect()
}

/// A `side` x `side` block of neighboring tiles at the level center, as a viewer pans.
fn pan_reads(dims: Dims, side: u64) -> Vec<Read> {
    let t = u64::from(TILE);
    let start = |d: u64| (d / 2 / t).saturating_sub(side / 2);
    let (cx, cy) = (start(dims.0), start(dims.1));
    let mut reads = Vec::new();
    for row in cy..cy + side {
        for col in cx..cx + side {
            let (x, y) = (col * t, row * t);
            if x < dims.0 && y < dims.1 {
                reads.push((dims, x, y, TILE.min((dims.0 - x) as u32), TILE.min((dims.1 - y) as u32)));
            }
        }
    }
    reads
}

fn main() {
    println!("| slide | workload | OpenSlide ms | wsi-rs ms | wsi-rs speedup |");
    println!("|---|---|---:|---:|---:|");
    for path in std::env::args().skip(1) {
        bench(&path);
    }
}

fn bench(path: &str) {
    let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
    let name = match std::path::Path::new(path).parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) {
        Some(dir) => format!("{dir}/{name}"),
        None => name.to_string(),
    };
    let ms = |secs: Option<f64>, n: usize| secs.map_or("failed".into(), |s| format!("{:.2}", s * 1e3 / n as f64));
    let row = |workload: &str, n: usize, (os, wsi): (Option<f64>, Option<f64>)| {
        let speedup = match (os, wsi) {
            (Some(os), Some(wsi)) => format!("{:.2}x", os / wsi),
            _ => "-".into(),
        };
        println!("| {name} | {workload} | {} | {} | {speedup} |", ms(os, n), ms(wsi, n));
    };

    // Opening: fastest of ROUNDS each, alternating.
    let timed = |open: &dyn Fn() -> bool| {
        let start = Instant::now();
        open().then(|| start.elapsed().as_secs_f64())
    };
    let (mut os_open, mut wsi_open) = (None, None);
    for _ in 0..ROUNDS {
        let fastest = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(a, b)| a.min(b)).or(a).or(b);
        os_open = fastest(os_open, timed(&|| OpenSlide::open(path).is_ok()));
        wsi_open = fastest(wsi_open, timed(&|| Wsi::open(path).is_ok()));
    }
    row("open", 1, (os_open, wsi_open));

    let os = OpenSlide::open(path).inspect_err(|e| eprintln!("{name}: OpenSlide cannot open: {e}")).ok();
    let wsi = Wsi::open(path).inspect_err(|e| eprintln!("{name}: wsi-rs cannot open: {e}")).ok();
    let os_levels = os.as_ref().map(Reader::levels);
    // Benchmark the wsi-rs scene whose full-resolution size matches OpenSlide's (else the first).
    let scene = wsi.as_ref().map_or(0, |w| {
        let scenes = &w.0.dataset().scenes;
        let same = |s: &wsi_rs::Scene| Some(s.series[0].levels[0].dimensions) == os_levels.as_ref().map(|l| l[0]);
        scenes.iter().position(same).unwrap_or(0)
    });
    let wsi_levels = wsi.map(|w| with_scene(w, scene).levels());
    eprintln!("{name}: OpenSlide levels {os_levels:?}\n{name}: wsi-rs levels {wsi_levels:?}");
    // Levels both libraries have, by size; all of one library's when the other cannot open the file.
    let shared: Vec<Dims> = match (&os_levels, &wsi_levels) {
        (Some(a), Some(b)) => a.iter().copied().filter(|d| b.contains(d)).collect(),
        (Some(l), None) | (None, Some(l)) => l.clone(),
        (None, None) => return,
    };
    let Some(&full) = shared.first() else {
        eprintln!("{name}: the libraries report no level of the same size; skipped");
        return;
    };
    if os_levels.as_ref().is_some_and(|l| l[0] != full) {
        eprintln!("{name}: full resolution differs between libraries; skipped");
        return;
    }

    // Same pixels? Mean absolute difference per channel over 20 of the timed level-0 tiles.
    // "Tissue tiles" counts those that are not blank background, where agreement means something.
    if os_levels.is_some() && wsi_levels.is_some() {
        let probes = random_reads(full, TILE, 20, 1);
        let read_all = |a: Result<OpenSlide, String>, b: Result<Wsi, String>| {
            let (a, b) = (a?, with_scene(b?, scene));
            probes.iter().map(|&r| Ok((a.read(r)?, b.read(r)?))).collect::<Result<Vec<_>, String>>()
        };
        match read_all(OpenSlide::open(path), Wsi::open(path)) {
            Ok(pairs) => {
                let (mut sum, mut worst, mut len, mut tissue) = (0u64, 0u8, 0usize, 0);
                for (a, b) in &pairs {
                    assert_eq!(a.len(), b.len(), "tile sizes differ");
                    sum += a.iter().zip(b).map(|(p, q)| u64::from(p.abs_diff(*q))).sum::<u64>();
                    worst = worst.max(a.iter().zip(b).map(|(p, q)| p.abs_diff(*q)).max().unwrap_or(0));
                    len += a.len();
                    tissue += usize::from(a.iter().max().unwrap_or(&0) - a.iter().min().unwrap_or(&0) > 64);
                }
                let mean = sum as f64 / len as f64;
                eprintln!("{name}: pixel difference mean {mean:.3}, max {worst}; {tissue}/20 tissue tiles");
            }
            Err(e) => eprintln!("{name}: pixel check failed: {e}"),
        }
    }

    let mid = shared[shared.len() / 2];
    let workloads: [(&str, Vec<Read>, usize); 6] = [
        ("256 px tiles, level 0, random", random_reads(full, TILE, 200, 1), 1),
        ("256 px tiles, level 0, panning", pan_reads(full, 12), 1),
        ("256 px tiles, middle level, random", random_reads(mid, TILE, 200, 2), 1),
        ("2048 px regions, level 0", random_reads(full, 2048, 8, 3), 1),
        ("256 px tiles, level 0, 8 threads", random_reads(full, TILE, 800, 4), THREADS),
        ("256 px tiles, level 0, panning, 8 threads", pan_reads(full, 24), THREADS),
    ];
    for (workload, reads, threads) in workloads {
        row(workload, reads.len(), race(path, scene, &reads, threads));
    }
}
