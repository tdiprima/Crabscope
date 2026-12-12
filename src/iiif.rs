//! IIIF Image API 3.0 request parsing and `info.json`, as pure functions.
//! Spec: <https://iiif.io/api/image/3.0/>. Compliance: level 1 plus the
//! `extraFeatures` listed in [`info`].

use serde_json::{Value, json};

/// Largest image Crabscope returns, per side.
pub const MAX_SIDE: u32 = 4096;

/// A rectangle in full-resolution (level 0) pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Parses the region segment against a `width` x `height` image. Regions that run
/// past the image edge are cropped to it; regions entirely outside it are errors.
pub fn region(s: &str, width: u32, height: u32) -> Option<Area> {
    let (x, y, w, h) = match s {
        "full" => (0, 0, width, height),
        "square" => {
            let side = width.min(height);
            ((width - side) / 2, (height - side) / 2, side, side)
        }
        _ => match s.strip_prefix("pct:") {
            Some(pct) => {
                let [x, y, w, h] = four::<f64>(pct)?;
                if [x, y, w, h].iter().any(|v| !v.is_finite() || *v < 0.0) {
                    return None;
                }
                let px = |v: f64, full: u32| (v * f64::from(full) / 100.0).round() as u32;
                (px(x, width), px(y, height), px(w, width), px(h, height))
            }
            None => {
                let [x, y, w, h] = four::<u32>(s)?;
                (x, y, w, h)
            }
        },
    };
    if w == 0 || h == 0 || x >= width || y >= height {
        return None;
    }
    Some(Area { x, y, w: w.min(width - x), h: h.min(height - y) })
}

/// Parses the size segment for a region of `rw` x `rh` pixels. Sizes larger than
/// the region need the `^` prefix; sizes over [`MAX_SIDE`] are errors, except `max`,
/// which is fitted to it.
pub fn size(s: &str, rw: u32, rh: u32) -> Option<(u32, u32)> {
    let (upscale, s) = match s.strip_prefix('^') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let (rw_f, rh_f) = (f64::from(rw), f64::from(rh));
    let limit = f64::from(MAX_SIDE);
    let (w, h) = if s == "max" {
        let fit = (limit / rw_f).min(limit / rh_f);
        let scale = if upscale { fit } else { fit.min(1.0) };
        ((rw_f * scale).round(), (rh_f * scale).round())
    } else if let Some(pct) = s.strip_prefix("pct:") {
        let n: f64 = pct.parse().ok()?;
        if !n.is_finite() || n <= 0.0 {
            return None;
        }
        ((rw_f * n / 100.0).round(), (rh_f * n / 100.0).round())
    } else if let Some(confined) = s.strip_prefix('!') {
        let (w, h) = pair(confined)?;
        let fit = (f64::from(w) / rw_f).min(f64::from(h) / rh_f);
        let scale = if upscale { fit } else { fit.min(1.0) };
        ((rw_f * scale).round(), (rh_f * scale).round())
    } else {
        match s.split_once(',')? {
            (w, "") => {
                let w = positive(w)?;
                (f64::from(w), (f64::from(w) * rh_f / rw_f).round())
            }
            ("", h) => {
                let h = positive(h)?;
                ((f64::from(h) * rw_f / rh_f).round(), f64::from(h))
            }
            _ => {
                let (w, h) = pair(s)?;
                (f64::from(w), f64::from(h))
            }
        }
    };
    let (w, h) = (w.max(1.0), h.max(1.0));
    if w > limit || h > limit || (!upscale && (w > rw_f || h > rh_f)) {
        return None;
    }
    Some((w as u32, h as u32))
}

/// Checks rotation, quality and format. Only `0`, `default`/`color` and `jpg`.
pub fn rendering(rotation: &str, quality_format: &str) -> bool {
    rotation == "0" && matches!(quality_format, "default.jpg" | "color.jpg")
}

/// `info.json` for a `width` x `height` image served at `id` (the absolute base URI).
pub fn info(id: &str, width: u32, height: u32, tile: u32) -> Value {
    // Factors down to the level where the whole image fits in one tile.
    let mut scale_factors = vec![1u32];
    while width.max(height).div_ceil(*scale_factors.last().unwrap()) > tile {
        scale_factors.push(scale_factors.last().unwrap() * 2);
    }
    json!({
        "@context": "http://iiif.io/api/image/3/context.json",
        "id": id,
        "type": "ImageService3",
        "protocol": "http://iiif.io/api/image",
        "profile": "level1",
        "width": width,
        "height": height,
        "maxWidth": MAX_SIDE,
        "maxHeight": MAX_SIDE,
        "tiles": [{ "width": tile, "height": tile, "scaleFactors": scale_factors }],
        "extraFeatures": ["jsonldMediaType", "regionByPct", "sizeByConfinedWh", "sizeByPct", "sizeUpscaling"],
    })
}

fn four<T: std::str::FromStr>(s: &str) -> Option<[T; 4]> {
    let mut it = s.split(',').map(|v| v.parse().ok());
    let out = [it.next()??, it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(out)
}

fn pair(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once(',')?;
    Some((positive(w)?, positive(h)?))
}

fn positive(s: &str) -> Option<u32> {
    s.parse().ok().filter(|&v| v > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn a(x: u32, y: u32, w: u32, h: u32) -> Option<Area> {
        Some(Area { x, y, w, h })
    }

    #[test]
    fn regions() {
        assert_eq!(region("full", 1000, 500), a(0, 0, 1000, 500));
        assert_eq!(region("square", 1000, 500), a(250, 0, 500, 500));
        assert_eq!(region("square", 500, 1000), a(0, 250, 500, 500));
        assert_eq!(region("10,20,30,40", 1000, 500), a(10, 20, 30, 40));
        assert_eq!(region("900,400,500,500", 1000, 500), a(900, 400, 100, 100), "cropped to edge");
        assert_eq!(region("pct:10,20,50,50", 1000, 500), a(100, 100, 500, 250));
        for bad in ["1000,0,10,10", "0,500,10,10", "0,0,0,10", "1,2,3", "1,2,3,4,5", "-1,0,10,10", "pct:-1,0,5,5", "pct:a,0,5,5", "nope"] {
            assert_eq!(region(bad, 1000, 500), None, "{bad}");
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(size("max", 1000, 500), Some((1000, 500)));
        assert_eq!(size("max", 46000, 32914), Some((4096, 2931)), "fitted to MAX_SIDE");
        assert_eq!(size("^max", 1000, 500), Some((4096, 2048)));
        assert_eq!(size("500,", 1000, 500), Some((500, 250)));
        assert_eq!(size(",250", 1000, 500), Some((500, 250)));
        assert_eq!(size("pct:50", 1000, 500), Some((500, 250)));
        assert_eq!(size("300,100", 1000, 500), Some((300, 100)));
        assert_eq!(size("!300,300", 1000, 500), Some((300, 150)));
        assert_eq!(size("!3000,3000", 1000, 500), Some((1000, 500)), "confined, no upscale");
        assert_eq!(size("^2000,", 1000, 500), Some((2000, 1000)));
        for bad in ["2000,", ",600", "pct:150", "1001,500", "^5000,", "pct:0", "0,0", "0,", ",0", "!0,5", "abc", "1,2,3", ""] {
            assert_eq!(size(bad, 1000, 500), None, "{bad}");
        }
    }

    #[test]
    fn rotation_quality_format() {
        assert!(rendering("0", "default.jpg") && rendering("0", "color.jpg"));
        assert!(!rendering("90", "default.jpg") && !rendering("!0", "default.jpg"));
        assert!(!rendering("0", "gray.jpg") && !rendering("0", "default.png"));
    }

    #[test]
    fn info_scale_factors() {
        let v = info("http://h/iiif/x", 46000, 32914, 256);
        assert_eq!(v["tiles"][0]["scaleFactors"], json!([1, 2, 4, 8, 16, 32, 64, 128, 256]));
        assert_eq!((v["width"].as_u64(), v["type"].as_str()), (Some(46000), Some("ImageService3")));
    }
}
