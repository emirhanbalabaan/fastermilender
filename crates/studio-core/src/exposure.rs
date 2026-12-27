use image::{DynamicImage, GenericImageView};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShotExposureMetrics {
    pub shot_index: usize,
    pub mean_luminance: f32,
    pub dark_pixel_pct: f32,
    pub bright_pixel_pct: f32,
    pub contrast_p95_p05: f32,
    /// "ok" | "underexposed" | "overexposed" | "low_contrast"
    pub status: String,
    pub recommendation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExposureReport {
    pub ok: bool,
    pub image_path: String,
    pub width: u32,
    pub height: u32,
    pub shots: Vec<ShotExposureMetrics>,
    pub warnings: Vec<String>,
}

fn rec709_luma(r: u8, g: u8, b: u8) -> f32 {
    0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32
}

/// Analyzes a storyboard PNG contact sheet (supports both `Rows = Shots × 3 Columns`
/// and legacy single-row horizontal strips) and flags shots that are too dark for mobile
/// YouTube Shorts viewing, blown out, or flat/low-contrast.
pub fn analyze_storyboard_png(path: &Path, shot_count: usize) -> Result<ExposureReport, image::ImageError> {
    let img: DynamicImage = image::open(path)?;
    let (w, h) = img.dimensions();
    let count = shot_count.max(1);
    let legacy_horizontal = count > 1 && (w as f32 > h as f32 * 1.25);

    let mut shots = Vec::with_capacity(count);
    let mut warnings = Vec::new();

    for idx in 0..count {
        let (x0, y0, x1, y1) = if legacy_horizontal {
            let cw = w / count as u32;
            let sx = idx as u32 * cw;
            let pad = (cw / 25).max(4);
            (sx + pad, 16.min(h / 4), (sx + cw).saturating_sub(pad), h.saturating_sub(16.min(h / 4)))
        } else {
            let rh = h / count as u32;
            let sy = idx as u32 * rh;
            let pad_x = (w / 40).max(6);
            let pad_y = (rh / 25).max(6);
            (pad_x, sy + pad_y, w.saturating_sub(pad_x), (sy + rh).saturating_sub(pad_y))
        };

        let mut hist = [0u64; 256];
        let mut sum_y = 0.0f64;
        let mut dark = 0u64;
        let mut bright = 0u64;
        let mut total = 0u64;

        let step = if (x1.saturating_sub(x0)) * (y1.saturating_sub(y0)) > 200_000 { 2 } else { 1 };
        let mut y = y0;
        while y < y1 {
            let mut x = x0;
            while x < x1 {
                let p = img.get_pixel(x, y);
                let luma = rec709_luma(p[0], p[1], p[2]);
                let bin = (luma.round() as i32).clamp(0, 255) as usize;
                hist[bin] += 1;
                sum_y += luma as f64;
                if luma < 18.0 {
                    dark += 1;
                } else if luma > 248.0 {
                    bright += 1;
                }
                total += 1;
                x += step;
            }
            y += step;
        }

        if total == 0 {
            continue;
        }

        let mean = (sum_y / total as f64) as f32;
        let dark_pct = (dark as f64 / total as f64 * 100.0) as f32;
        let bright_pct = (bright as f64 / total as f64 * 100.0) as f32;

        // Compute p05 and p95 percentiles
        let target_p05 = (total as f64 * 0.05) as u64;
        let target_p95 = (total as f64 * 0.95) as u64;
        let mut acc = 0u64;
        let mut p05 = 0u8;
        let mut p95 = 255u8;
        let mut got_p05 = false;
        for (bin, &c) in hist.iter().enumerate() {
            acc += c;
            if !got_p05 && acc >= target_p05 {
                p05 = bin as u8;
                got_p05 = true;
            }
            if acc >= target_p95 {
                p95 = bin as u8;
                break;
            }
        }
        let contrast = (p95 as f32 - p05 as f32).max(0.0);

        let (status, rec) = if dark_pct > 75.0 || mean < 20.0 {
            let msg = format!(
                "UNDEREXPOSED_DARK_SHOT (shot {}): {:.1}% near-black pixels, mean luma {:.1}. Add prop='flashlight', lower fog_density, or switch atmosphere to 'moonlit_fog'/'warm_noir'.",
                idx + 1,
                dark_pct,
                mean
            );
            warnings.push(msg.clone());
            ("underexposed".to_string(), Some(msg))
        } else if bright_pct > 35.0 || mean > 218.0 {
            let msg = format!(
                "OVEREXPOSED_BLOWN_SHOT (shot {}): {:.1}% clipped-white pixels, mean luma {:.1}. Reduce light_beams or avoid flash_cut peak at storyboard mid-frame.",
                idx + 1,
                bright_pct,
                mean
            );
            warnings.push(msg.clone());
            ("overexposed".to_string(), Some(msg))
        } else if contrast < 26.0 {
            let msg = format!(
                "FLAT_LOW_CONTRAST (shot {}): p95-p05 spread is only {:.1}. Lower fog_density or enable light_beams for stronger subject separation.",
                idx + 1,
                contrast
            );
            warnings.push(msg.clone());
            ("low_contrast".to_string(), Some(msg))
        } else {
            ("ok".to_string(), None)
        };

        shots.push(ShotExposureMetrics {
            shot_index: idx,
            mean_luminance: (mean * 10.0).round() / 10.0,
            dark_pixel_pct: (dark_pct * 10.0).round() / 10.0,
            bright_pixel_pct: (bright_pct * 10.0).round() / 10.0,
            contrast_p95_p05: (contrast * 10.0).round() / 10.0,
            status,
            recommendation: rec,
        });
    }

    Ok(ExposureReport {
        ok: warnings.is_empty(),
        image_path: path.display().to_string(),
        width: w,
        height: h,
        shots,
        warnings,
    })
}
