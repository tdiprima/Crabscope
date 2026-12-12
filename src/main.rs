use openslide_rs::OpenSlide;
use std::process::ExitCode;

fn main() -> ExitCode {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "slides/CMU-1.svs".to_string());

    let slide = match OpenSlide::new(&path) {
        Ok(slide) => slide,
        Err(e) => {
            eprintln!("cannot open {path}: {e}");
            eprintln!("run scripts/fetch-slides.sh first");
            return ExitCode::FAILURE;
        }
    };

    let dims = slide.all_level_dimensions();
    let downsamples = slide.all_level_downsamples();
    println!("{path}");
    println!("dimensions: {} x {}", dims[0].w, dims[0].h);
    println!("levels: {}", slide.level_count());
    for (level, (size, ds)) in dims.iter().zip(downsamples).enumerate() {
        println!("  level {level}: {} x {} (downsample {ds:.2})", size.w, size.h);
    }
    ExitCode::SUCCESS
}
