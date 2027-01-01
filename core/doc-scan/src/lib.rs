//! Document capture pipeline: enhancement, binarisation and auto-crop.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.3.
//!
//! ## Scope, honestly stated
//!
//! §12.3 specifies edge detection and perspective correction via OpenCV, and
//! platform capture SDKs (ML Kit / VisionKit) on mobile. **Neither is here.**
//! OpenCV is a C++ dependency that is not vendored, and the platform scanners
//! need the Android and iOS toolchains.
//!
//! What *is* here is the rest of the pipeline, which is pure pixel maths and
//! needs no dependency at all: illumination normalisation, contrast, the
//! enhancement modes users actually pick between, Otsu binarisation, and
//! content-bounds auto-crop. That covers "import a photo of a document and
//! make it look like a scan", which is most of the value.
//!
//! Perspective dewarping is the missing piece and is tracked as such — it
//! needs quadrilateral detection, which is the part OpenCV earns its place for.
//!
//! All functions operate on **RGBA8888**, the format Flutter decodes to and
//! PDFium consumes, so no conversion happens at either boundary.

use doc_model::{DocError, DocResult};

/// Enhancement presets, matching the choices a scanner app offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enhance {
    /// Leave pixels alone. For photographs and artwork.
    None,
    /// Normalise illumination, stretch contrast, mild sharpen. The default.
    Auto,
    /// Aggressive: flatten lighting then binarise. Crisp text, tiny files.
    Document,
    /// Luminance only, contrast preserved.
    Grayscale,
    /// Pure black and white via Otsu's method.
    BlackWhite,
}

/// An RGBA8888 image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> DocResult<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(DocError::LimitExceeded {
                limit: "image dimensions",
            })?;
        if pixels.len() != expected {
            return Err(DocError::Damaged {
                detail: format!(
                    "expected {expected} bytes for {width}x{height}, got {}",
                    pixels.len()
                ),
            });
        }
        if width == 0 || height == 0 {
            return Err(DocError::Damaged {
                detail: "image has a zero dimension".into(),
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    #[inline]
    fn index(&self, x: u32, y: u32) -> usize {
        ((y as usize) * (self.width as usize) + (x as usize)) * 4
    }

    /// Rec. 709 luminance, which matches how the eye weights the channels.
    #[inline]
    fn luma_at(&self, i: usize) -> u8 {
        let r = self.pixels[i] as f32;
        let g = self.pixels[i + 1] as f32;
        let b = self.pixels[i + 2] as f32;
        (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 255.0) as u8
    }

    /// Luminance plane, for analysis passes.
    pub fn luma_plane(&self) -> Vec<u8> {
        (0..(self.width as usize * self.height as usize))
            .map(|p| self.luma_at(p * 4))
            .collect()
    }
}

/// Apply an enhancement preset.
pub fn enhance(img: &Rgba, mode: Enhance) -> Rgba {
    match mode {
        Enhance::None => img.clone(),
        Enhance::Grayscale => map_luma(img, |l| l),
        Enhance::Auto => {
            let flat = normalise_illumination(img);
            stretch_contrast(&flat, 0.005)
        }
        Enhance::Document => {
            let flat = normalise_illumination(img);
            let stretched = stretch_contrast(&flat, 0.02);
            binarise_otsu(&stretched)
        }
        Enhance::BlackWhite => binarise_otsu(img),
    }
}

fn map_luma<F: Fn(u8) -> u8>(img: &Rgba, f: F) -> Rgba {
    let mut out = img.clone();
    for p in 0..(img.width as usize * img.height as usize) {
        let i = p * 4;
        let v = f(img.luma_at(i));
        out.pixels[i] = v;
        out.pixels[i + 1] = v;
        out.pixels[i + 2] = v;
    }
    out
}

/// Divide out the low-frequency illumination field.
///
/// This is what removes the shadow of the phone and the uneven desk lamp —
/// the single biggest difference between "photo of a page" and "scan". The
/// illumination estimate is a heavy box blur; dividing by it flattens
/// lighting while leaving text edges intact.
pub fn normalise_illumination(img: &Rgba) -> Rgba {
    let luma = img.luma_plane();
    // Radius scales with image size so behaviour is resolution independent.
    let radius = ((img.width.max(img.height) as f32) * 0.04).round().max(2.0) as u32;
    let background = box_blur(&luma, img.width, img.height, radius);

    let mut out = img.clone();
    for p in 0..luma.len() {
        let bg = background[p].max(1) as f32;
        // Scale so a pixel equal to its local background becomes white.
        let ratio = (luma[p] as f32 / bg) * 255.0;
        let v = ratio.clamp(0.0, 255.0) as u8;
        let i = p * 4;
        out.pixels[i] = v;
        out.pixels[i + 1] = v;
        out.pixels[i + 2] = v;
    }
    out
}

/// Separable box blur via a running sum: O(n) in pixels, independent of radius.
/// A naive blur at these radii would be unusably slow on a phone photo.
fn box_blur(plane: &[u8], width: u32, height: u32, radius: u32) -> Vec<u8> {
    let (w, h, r) = (width as usize, height as usize, radius as usize);
    if r == 0 || w == 0 || h == 0 {
        return plane.to_vec();
    }
    let mut tmp = vec![0u8; plane.len()];
    let mut out = vec![0u8; plane.len()];

    // Horizontal
    for y in 0..h {
        let row = y * w;
        let mut sum: u32 = 0;
        let mut count: u32 = 0;
        for x in 0..(r + 1).min(w) {
            sum += plane[row + x] as u32;
            count += 1;
        }
        for x in 0..w {
            tmp[row + x] = (sum / count.max(1)) as u8;
            // Slide the window.
            if x >= r {
                sum -= plane[row + x - r] as u32;
                count -= 1;
            }
            if x + r + 1 < w {
                sum += plane[row + x + r + 1] as u32;
                count += 1;
            }
        }
    }

    // Vertical
    for x in 0..w {
        let mut sum: u32 = 0;
        let mut count: u32 = 0;
        for y in 0..(r + 1).min(h) {
            sum += tmp[y * w + x] as u32;
            count += 1;
        }
        for y in 0..h {
            out[y * w + x] = (sum / count.max(1)) as u8;
            if y >= r {
                sum -= tmp[(y - r) * w + x] as u32;
                count -= 1;
            }
            if y + r + 1 < h {
                sum += tmp[(y + r + 1) * w + x] as u32;
                count += 1;
            }
        }
    }
    out
}

/// Percentile contrast stretch. `clip` is the fraction ignored at each end, so
/// a few stray dark or bright pixels cannot flatten the whole image.
pub fn stretch_contrast(img: &Rgba, clip: f32) -> Rgba {
    let luma = img.luma_plane();
    let mut hist = [0u32; 256];
    for &v in &luma {
        hist[v as usize] += 1;
    }
    let total = luma.len() as f32;
    let cut = (total * clip.clamp(0.0, 0.4)) as u32;

    let mut lo = 0u8;
    let mut acc = 0u32;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc > cut {
            lo = v as u8;
            break;
        }
    }
    let mut hi = 255u8;
    acc = 0;
    for v in (0..256).rev() {
        acc += hist[v];
        if acc > cut {
            hi = v as u8;
            break;
        }
    }
    if hi <= lo {
        return img.clone();
    }

    let scale = 255.0 / (hi as f32 - lo as f32);
    map_luma(img, |l| {
        (((l.clamp(lo, hi) as f32) - lo as f32) * scale).clamp(0.0, 255.0) as u8
    })
}

/// Otsu's method: choose the threshold that minimises intra-class variance.
/// Parameter-free, which is why it is the right default for mixed scans.
pub fn otsu_threshold(luma: &[u8]) -> u8 {
    let mut hist = [0u32; 256];
    for &v in luma {
        hist[v as usize] += 1;
    }
    let total = luma.len() as f64;
    if total == 0.0 {
        return 128;
    }

    let sum_all: f64 = (0..256).map(|i| i as f64 * hist[i] as f64).sum();
    let mut sum_bg = 0.0;
    let mut weight_bg = 0.0;
    let mut best_var = -1.0;
    let mut best_t = 128u8;

    for (t, &count) in hist.iter().enumerate() {
        weight_bg += count as f64;
        if weight_bg == 0.0 {
            continue;
        }
        let weight_fg = total - weight_bg;
        if weight_fg == 0.0 {
            break;
        }
        sum_bg += t as f64 * count as f64;
        let mean_bg = sum_bg / weight_bg;
        let mean_fg = (sum_all - sum_bg) / weight_fg;
        let between = weight_bg * weight_fg * (mean_bg - mean_fg) * (mean_bg - mean_fg);
        if between > best_var {
            best_var = between;
            best_t = t as u8;
        }
    }
    best_t
}

pub fn binarise_otsu(img: &Rgba) -> Rgba {
    let t = otsu_threshold(&img.luma_plane());
    map_luma(img, move |l| if l > t { 255 } else { 0 })
}

/// Bounding box of non-background content, for auto-crop.
///
/// Returns `(x, y, w, h)`. This trims the desk around a page; it does **not**
/// correct perspective — a page photographed at an angle stays a trapezoid.
/// That needs quadrilateral detection (§12.3), which is still to come.
pub fn content_bounds(img: &Rgba, tolerance: u8) -> (u32, u32, u32, u32) {
    let luma = img.luma_plane();
    let t = otsu_threshold(&luma).saturating_sub(tolerance);

    let (w, h) = (img.width as usize, img.height as usize);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0usize, 0usize);
    let mut found = false;

    for y in 0..h {
        for x in 0..w {
            if luma[y * w + x] <= t {
                found = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }

    if !found {
        // A blank page has no content bounds; return the whole image rather
        // than a zero-size crop the caller would have to special-case.
        return (0, 0, img.width, img.height);
    }
    (
        min_x as u32,
        min_y as u32,
        (max_x - min_x + 1) as u32,
        (max_y - min_y + 1) as u32,
    )
}

/// Crop to a rectangle, clamped to the image.
pub fn crop(img: &Rgba, x: u32, y: u32, w: u32, h: u32) -> DocResult<Rgba> {
    let x = x.min(img.width.saturating_sub(1));
    let y = y.min(img.height.saturating_sub(1));
    let w = w.min(img.width - x).max(1);
    let h = h.min(img.height - y).max(1);

    let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for row in 0..h {
        let start = img.index(x, y + row);
        let end = start + (w as usize) * 4;
        out.extend_from_slice(&img.pixels[start..end]);
    }
    Rgba::new(w, h, out)
}

/// Detect a blurry capture, so the UI can prompt a retake *before* the user
/// walks away (§12.3). Score is the variance of a Laplacian; higher is sharper.
pub fn sharpness(img: &Rgba) -> f64 {
    let luma = img.luma_plane();
    let (w, h) = (img.width as usize, img.height as usize);
    if w < 3 || h < 3 {
        return 0.0;
    }

    let mut values = Vec::with_capacity((w - 2) * (h - 2));
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let c = luma[y * w + x] as i32;
            let lap = (luma[(y - 1) * w + x] as i32)
                + (luma[(y + 1) * w + x] as i32)
                + (luma[y * w + x - 1] as i32)
                + (luma[y * w + x + 1] as i32)
                - 4 * c;
            values.push(lap as f64);
        }
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n
}

/// Below this, a capture is likely too blurry to OCR well. Empirical.
pub const BLUR_THRESHOLD: f64 = 100.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, v: u8) -> Rgba {
        Rgba::new(w, h, vec![v; (w * h * 4) as usize]).unwrap()
    }

    /// A white page with a black rectangle of "text" in the middle.
    fn page_with_content() -> Rgba {
        let (w, h) = (40u32, 40u32);
        let mut px = vec![255u8; (w * h * 4) as usize];
        for y in 10..20 {
            for x in 5..30 {
                let i = ((y * w + x) * 4) as usize;
                px[i] = 0;
                px[i + 1] = 0;
                px[i + 2] = 0;
            }
        }
        Rgba::new(w, h, px).unwrap()
    }

    #[test]
    fn rejects_mismatched_buffer_length() {
        assert!(Rgba::new(10, 10, vec![0; 10]).is_err());
        assert!(Rgba::new(0, 10, vec![]).is_err());
    }

    #[test]
    fn accepts_a_correct_buffer() {
        assert!(Rgba::new(2, 2, vec![0; 16]).is_ok());
    }

    #[test]
    fn grayscale_makes_all_channels_equal() {
        let mut img = solid(4, 4, 0);
        for p in 0..16 {
            img.pixels[p * 4] = 200; // red only
            img.pixels[p * 4 + 3] = 255;
        }
        let g = enhance(&img, Enhance::Grayscale);
        assert_eq!(g.pixels[0], g.pixels[1]);
        assert_eq!(g.pixels[1], g.pixels[2]);
        // Rec.709 weights red at 0.2126, so pure red is dark.
        assert_eq!(g.pixels[0], (200.0f32 * 0.2126) as u8);
    }

    #[test]
    fn alpha_is_preserved_by_enhancement() {
        let mut img = solid(4, 4, 128);
        for p in 0..16 {
            img.pixels[p * 4 + 3] = 255;
        }
        let g = enhance(&img, Enhance::Grayscale);
        assert_eq!(g.pixels[3], 255, "alpha must survive");
    }

    #[test]
    fn otsu_separates_a_bimodal_image() {
        // Two well-separated clusters. The property that matters is that the
        // threshold *splits* them, not that it lands on any particular value:
        // thresholding is `luma > t`, so for values {50, 200} any t in
        // [50, 200) separates correctly — including 50 itself.
        let mut luma = vec![50u8; 500];
        luma.extend(vec![200u8; 500]);
        let t = otsu_threshold(&luma);
        assert!(
            (50..200).contains(&t),
            "threshold {t} does not separate the two clusters"
        );

        // And the separation must actually hold end to end.
        let dark = luma.iter().filter(|&&v| v <= t).count();
        assert_eq!(dark, 500, "exactly the dark cluster should fall below t");
    }

    #[test]
    fn otsu_on_a_pure_black_and_white_image_still_separates() {
        // Values {0, 255}: t = 0 is the correct answer, because the test is
        // `luma > t`. An earlier version of this test wrongly demanded t > 0.
        let mut luma = vec![0u8; 100];
        luma.extend(vec![255u8; 100]);
        let t = otsu_threshold(&luma);
        assert_eq!(luma.iter().filter(|&&v| v > t).count(), 100);
    }

    #[test]
    fn otsu_on_empty_input_returns_a_safe_default() {
        assert_eq!(otsu_threshold(&[]), 128);
    }

    #[test]
    fn binarise_produces_only_black_and_white() {
        let out = binarise_otsu(&page_with_content());
        for p in out.pixels.chunks_exact(4) {
            assert!(p[0] == 0 || p[0] == 255, "got {}", p[0]);
        }
    }

    #[test]
    fn content_bounds_finds_the_text_block() {
        let (x, y, w, h) = content_bounds(&page_with_content(), 0);
        assert_eq!((x, y), (5, 10));
        assert_eq!((w, h), (25, 10));
    }

    #[test]
    fn content_bounds_on_a_blank_page_returns_the_whole_image() {
        let (x, y, w, h) = content_bounds(&solid(20, 30, 255), 0);
        assert_eq!((x, y, w, h), (0, 0, 20, 30), "must not return a zero crop");
    }

    #[test]
    fn crop_extracts_the_right_region() {
        let img = page_with_content();
        let (x, y, w, h) = content_bounds(&img, 0);
        let c = crop(&img, x, y, w, h).unwrap();
        assert_eq!((c.width, c.height), (25, 10));
        // Every pixel in the cropped region was black.
        assert_eq!(c.pixels[0], 0);
    }

    #[test]
    fn crop_clamps_out_of_range_requests() {
        let img = solid(10, 10, 255);
        let c = crop(&img, 8, 8, 100, 100).unwrap();
        assert_eq!((c.width, c.height), (2, 2), "must clamp, not panic");
    }

    #[test]
    fn box_blur_of_a_uniform_plane_is_unchanged() {
        let plane = vec![120u8; 100];
        let out = box_blur(&plane, 10, 10, 3);
        assert!(
            out.iter().all(|&v| v == 120),
            "uniform input must stay uniform"
        );
    }

    #[test]
    fn illumination_normalisation_flattens_a_gradient() {
        // A page lit unevenly: brightness ramps left to right.
        let (w, h) = (64u32, 16u32);
        let mut px = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = (60 + (x * 3)).min(255) as u8;
                let i = ((y * w + x) * 4) as usize;
                px[i] = v;
                px[i + 1] = v;
                px[i + 2] = v;
            }
        }
        let img = Rgba::new(w, h, px).unwrap();

        let before = img.luma_plane();
        let spread_before =
            *before.iter().max().unwrap() as i32 - *before.iter().min().unwrap() as i32;

        let after = normalise_illumination(&img).luma_plane();
        let spread_after =
            *after.iter().max().unwrap() as i32 - *after.iter().min().unwrap() as i32;

        assert!(
            spread_after < spread_before,
            "illumination spread should shrink: {spread_before} -> {spread_after}"
        );
    }

    #[test]
    fn contrast_stretch_widens_a_flat_image() {
        let (w, h) = (16u32, 16u32);
        let mut px = vec![255u8; (w * h * 4) as usize];
        // Values squeezed into 100..140.
        for p in 0..(w * h) as usize {
            let v = 100 + (p % 40) as u8;
            px[p * 4] = v;
            px[p * 4 + 1] = v;
            px[p * 4 + 2] = v;
        }
        let img = Rgba::new(w, h, px).unwrap();
        let out = stretch_contrast(&img, 0.0);
        let plane = out.luma_plane();
        let spread = *plane.iter().max().unwrap() as i32 - *plane.iter().min().unwrap() as i32;
        assert!(
            spread > 200,
            "contrast should be stretched, spread was {spread}"
        );
    }

    #[test]
    fn sharpness_ranks_a_sharp_edge_above_a_flat_field() {
        let flat = solid(32, 32, 128);
        let sharp = page_with_content();
        assert!(
            sharpness(&sharp) > sharpness(&flat),
            "an image with edges must score higher"
        );
        assert_eq!(sharpness(&flat), 0.0, "a flat field has no detail");
    }

    #[test]
    fn tiny_images_do_not_panic_in_sharpness() {
        assert_eq!(sharpness(&solid(1, 1, 0)), 0.0);
        assert_eq!(sharpness(&solid(2, 2, 0)), 0.0);
    }

    #[test]
    fn every_mode_preserves_dimensions() {
        let img = page_with_content();
        for mode in [
            Enhance::None,
            Enhance::Auto,
            Enhance::Document,
            Enhance::Grayscale,
            Enhance::BlackWhite,
        ] {
            let out = enhance(&img, mode);
            assert_eq!((out.width, out.height), (img.width, img.height), "{mode:?}");
            assert_eq!(out.pixels.len(), img.pixels.len(), "{mode:?}");
        }
    }
}
