//! Detection of the actual label area on a rendered page.
//!
//! DHL labels appear in several shapes:
//!
//! * business labels on the right half of an A4 landscape page, with a receipt
//!   or delivery note on the left,
//! * the private "Paketmarke" on the top half of an A4 portrait page,
//! * full-page 100x150 mm / A6 labels that need no cropping at all.
//!
//! The detector looks for the widest whitespace band that separates content
//! clusters (a gap between columns or rows), refines the result with the ink
//! bounding box and the PDF text layer, and falls back to a standard right-half
//! crop when no gap can be found. A configurable margin (mm) is added around
//! the result so barcodes close to an edge are not clipped.

use image::RgbaImage;

use crate::core::types::{CropMethod, CropResult, Rect, RectF, TextBox};

/// Relative width of the zone in which a separating gap is searched.
const GAP_SEARCH_START: f32 = 0.22;
const GAP_SEARCH_END: f32 = 0.92;

#[derive(Clone, Copy, Debug)]
struct Gap {
    start: usize,
    end: usize,
    fraction: f32,
}

/// Find the widest near-empty band in `profile` between the given relative
/// positions. `profile` holds the number of dark pixels per column or row.
fn find_gap(profile: &[u32], from_frac: f32, to_frac: f32, min_frac: f32) -> Option<Gap> {
    let n = profile.len();
    if n < 16 {
        return None;
    }
    let total: u64 = profile.iter().map(|&v| u64::from(v)).sum();
    if total == 0 {
        return None;
    }
    let mean = total as f32 / n as f32;
    let threshold = (mean * 0.04).max(1.0);
    let from = (n as f32 * from_frac) as usize;
    let to = ((n as f32 * to_frac) as usize).min(n);
    let min_width = ((n as f32 * min_frac).round() as usize).max(1);

    let mut best: Option<Gap> = None;
    let mut run_start: Option<usize> = None;
    for (i, &value) in profile.iter().enumerate() {
        if (value as f32) <= threshold {
            run_start.get_or_insert(i);
        } else if let Some(start) = run_start.take() {
            consider_gap(profile, start, i, from, to, min_width, &mut best);
        }
    }
    if let Some(start) = run_start {
        consider_gap(profile, start, n, from, to, min_width, &mut best);
    }
    best
}

fn consider_gap(
    profile: &[u32],
    start: usize,
    end: usize,
    from: usize,
    to: usize,
    min_width: usize,
    best: &mut Option<Gap>,
) {
    if start < from || end > to || end.saturating_sub(start) < min_width || start == 0 {
        return;
    }
    let n = profile.len();
    let left: u64 = profile[..start].iter().map(|&v| u64::from(v)).sum();
    let right: u64 = profile[end..].iter().map(|&v| u64::from(v)).sum();
    if left == 0 || right == 0 {
        return;
    }
    // Prefer gaps that separate two similarly content-rich areas; this avoids
    // mistaking a wide empty margin inside the receipt for the label boundary.
    let balance = (left.min(right) as f32) / (left.max(right) as f32);
    let score = (end - start) as f32 * (0.35 + 0.65 * balance);
    let current_score = best.map(|g| (g.end - g.start) as f32 * 0.7).unwrap_or(0.0);
    if score > current_score {
        *best = Some(Gap {
            start,
            end,
            fraction: (end - start) as f32 / n as f32,
        });
    }
}

/// Locate a printed cut line (usually with scissors symbols) on a page.
///
/// DHL puts such a line across the full width or height between the label and
/// the receipt. It is often only a few pixels wide, so this scans at full
/// resolution along one axis while sampling the other.
fn find_cut_lines(image: &RgbaImage) -> (Option<u32>, Option<u32>) {
    let (w, h) = image.dimensions();
    let step_x = w.div_ceil(800).max(1);
    let step_y = h.div_ceil(800).max(1);
    let samples_x = w.div_ceil(step_x).max(1);
    let samples_y = h.div_ceil(step_y).max(1);
    let is_dark = |x: u32, y: u32| {
        let p = image.get_pixel(x, y);
        if p[3] < 32 {
            return false;
        }
        (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000 < 160
    };

    let y_start = (h as f32 * 0.15) as u32;
    let y_end = ((h as f32 * 0.85) as u32).min(h);
    let mut best_row: Option<(u32, u32)> = None; // (count, y)
    for y in y_start..y_end {
        let count = (0..w)
            .step_by(step_x as usize)
            .filter(|&x| is_dark(x, y))
            .count() as u32;
        // A real cut line is thin: its neighbours are mostly white. A large
        // solid text/barcode block is not, even when it spans many rows.
        let isolated = y >= 9
            && y + 9 < h
            && (6..=9).all(|d| {
                let above = (0..w)
                    .step_by(step_x as usize)
                    .filter(|&x| is_dark(x, y - d))
                    .count() as f32;
                let below = (0..w)
                    .step_by(step_x as usize)
                    .filter(|&x| is_dark(x, y + d))
                    .count() as f32;
                above < samples_x as f32 * 0.25 && below < samples_x as f32 * 0.25
            });
        if count as f32 > samples_x as f32 * 0.7
            && isolated
            && best_row.is_none_or(|(best, _)| count > best)
        {
            best_row = Some((count, y));
        }
    }

    let x_start = (w as f32 * 0.15) as u32;
    let x_end = ((w as f32 * 0.85) as u32).min(w);
    let mut best_col: Option<(u32, u32)> = None; // (count, x)
    for x in x_start..x_end {
        let count = (0..h)
            .step_by(step_y as usize)
            .filter(|&y| is_dark(x, y))
            .count() as u32;
        let isolated = x >= 9
            && x + 9 < w
            && (6..=9).all(|d| {
                let left = (0..h)
                    .step_by(step_y as usize)
                    .filter(|&y| is_dark(x - d, y))
                    .count() as f32;
                let right = (0..h)
                    .step_by(step_y as usize)
                    .filter(|&y| is_dark(x + d, y))
                    .count() as f32;
                left < samples_y as f32 * 0.25 && right < samples_y as f32 * 0.25
            });
        if count as f32 > samples_y as f32 * 0.7
            && isolated
            && best_col.is_none_or(|(best, _)| count > best)
        {
            best_col = Some((count, x));
        }
    }

    (best_row.map(|(_, y)| y), best_col.map(|(_, x)| x))
}

struct Profiles {
    cols: Vec<u32>,
    rows: Vec<u32>,
    step: u32,
}

/// Build coarse ink profiles. Sampling keeps detection fast even for 600 dpi pages.
fn build_profiles(image: &RgbaImage) -> Profiles {
    let (w, h) = image.dimensions();
    let step = w.max(h).div_ceil(800).max(1);
    let cw = w.div_ceil(step);
    let ch = h.div_ceil(step);
    let mut cols = vec![0u32; cw as usize];
    let mut rows = vec![0u32; ch as usize];
    for y in (0..h).step_by(step as usize) {
        for x in (0..w).step_by(step as usize) {
            let p = image.get_pixel(x, y);
            if p[3] < 32 {
                continue;
            }
            let luma = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
            if luma < 205 {
                cols[(x / step) as usize] += 1;
                rows[(y / step) as usize] += 1;
            }
        }
    }
    Profiles { cols, rows, step }
}

/// Ink bounding box inside `area`, in full image pixels.
fn ink_bounds(image: &RgbaImage, area: &Rect) -> Option<Rect> {
    let step = area.width.max(area.height).div_ceil(800).max(1);
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let x_end = area.right().min(image.width());
    let y_end = area.bottom().min(image.height());
    for y in (area.y..y_end).step_by(step as usize) {
        for x in (area.x..x_end).step_by(step as usize) {
            let p = image.get_pixel(x, y);
            if p[3] < 32 {
                continue;
            }
            let luma = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
            if luma < 205 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x + 1);
                max_y = max_y.max(y + 1);
            }
        }
    }
    if max_x <= min_x || max_y <= min_y {
        None
    } else {
        Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
    }
}

/// Union of all word boxes whose centre lies inside `area`.
fn text_bounds(words: &[TextBox], area: &Rect) -> Option<RectF> {
    let mut acc: Option<RectF> = None;
    for word in words {
        let cx = word.rect.center_x();
        let cy = word.rect.center_y();
        if cx >= area.x as f32
            && cx <= area.right() as f32
            && cy >= area.y as f32
            && cy <= area.bottom() as f32
        {
            acc = Some(acc.map_or(word.rect, |a| a.union(&word.rect)));
        }
    }
    acc
}

fn rect_from_f(rect: RectF) -> Rect {
    Rect::new(
        rect.x.max(0.0) as u32,
        rect.y.max(0.0) as u32,
        rect.width.max(0.0) as u32,
        rect.height.max(0.0) as u32,
    )
}

fn refine(area: Rect, image: &RgbaImage, words: &[TextBox]) -> Rect {
    let ink = ink_bounds(image, &area);
    let text = text_bounds(words, &area).map(rect_from_f);
    let tight = match (ink, text) {
        (Some(a), Some(b)) => Some(a.union_rect(&b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let Some(tight) = tight else {
        return area;
    };
    // Only tighten if the content still fills a meaningful part of the candidate.
    if tight.area() * 3 < area.area() {
        return area;
    }
    let pad = ((area.width.max(area.height) as f32) * 0.012).round() as i64;
    tight.padded(pad, (image.width(), image.height()))
}

trait RectUnion {
    fn union_rect(&self, other: &Rect) -> Rect;
}

impl RectUnion for Rect {
    fn union_rect(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Rect::new(x, y, right - x, bottom - y)
    }
}

/// Detect the label rectangle and apply the configured margin in millimetres.
pub fn detect_crop(image: &RgbaImage, words: &[TextBox], margin_mm: f32, dpi: u16) -> CropResult {
    let (w, h) = image.dimensions();
    let bounds = (w, h);
    let profiles = build_profiles(image);
    let (cut_row, cut_col) = find_cut_lines(image);
    let vertical_gap = find_gap(&profiles.cols, GAP_SEARCH_START, GAP_SEARCH_END, 0.02);
    let horizontal_gap = find_gap(&profiles.rows, GAP_SEARCH_START, GAP_SEARCH_END, 0.02);

    let aspect = w as f32 / h as f32;
    let near_label_aspect = (0.55..=0.82).contains(&aspect) || (1.22..=1.82).contains(&aspect);
    let no_gap = vertical_gap.is_none() || vertical_gap.is_some_and(|g| g.fraction < 0.03);
    let no_row_gap = horizontal_gap.is_none() || horizontal_gap.is_some_and(|g| g.fraction < 0.03);
    let col_coverage =
        profiles.cols.iter().filter(|&&v| v > 0).count() as f32 / profiles.cols.len().max(1) as f32;
    let row_coverage =
        profiles.rows.iter().filter(|&&v| v > 0).count() as f32 / profiles.rows.len().max(1) as f32;
    let ink_coverage = col_coverage * row_coverage;
    let text_coverage = text_bounds(words, &Rect::new(0, 0, w, h))
        .map(|r| (r.width * r.height) / (w as f32 * h as f32))
        .unwrap_or(0.0);
    let looks_like_full_label = ink_coverage > 0.35 || text_coverage > 0.35;

    let (area, method, base_confidence, _) = if near_label_aspect
        && no_gap
        && no_row_gap
        && cut_row.is_none()
        && cut_col.is_none()
        && col_coverage > 0.0
        && looks_like_full_label
    {
        (Rect::new(0, 0, w, h), CropMethod::FullPage, 0.9, 0.0)
    } else {
        // (rectangle, method, confidence, selection score)
        let mut candidates: Vec<(Rect, CropMethod, f32, f32)> = Vec::new();
        if let Some(x) = cut_col {
            let x = x.saturating_add(2).min(w);
            candidates.push((
                Rect::new(x, 0, w - x, h),
                CropMethod::CutLineRight,
                0.92,
                2.0,
            ));
        }
        if let Some(y) = cut_row {
            let y = y.saturating_sub(2).min(h);
            candidates.push((Rect::new(0, 0, w, y), CropMethod::CutLineTop, 0.92, 1.9));
        }
        if let Some(gap) = vertical_gap {
            let x = ((gap.end as f32 + 0.5) * profiles.step as f32).round() as u32;
            let rect = Rect::new(x.min(w), 0, w.saturating_sub(x.min(w)), h);
            let confidence = 0.65 + (gap.fraction * 2.0).min(0.3);
            candidates.push((
                rect,
                CropMethod::RightSideGap,
                confidence,
                aspect_fit(rect.aspect()),
            ));
        }
        if let Some(gap) = horizontal_gap {
            let y = ((gap.start as f32) * profiles.step as f32).round() as u32;
            let rect = Rect::new(0, 0, w, y.min(h));
            let confidence = 0.65 + (gap.fraction * 2.0).min(0.3);
            candidates.push((
                rect,
                CropMethod::TopSideGap,
                confidence,
                aspect_fit(rect.aspect()),
            ));
        }

        candidates
            .into_iter()
            .max_by(|a, b| a.3.total_cmp(&b.3))
            .unwrap_or_else(|| {
                let has_ink = ink_bounds(image, &Rect::new(w / 2, 0, w - w / 2, h)).is_some();
                (
                    Rect::new(w / 2, 0, w - w / 2, h),
                    if has_ink {
                        CropMethod::FallbackRightHalf
                    } else {
                        CropMethod::EmptyPage
                    },
                    0.35,
                    0.0,
                )
            })
    };

    let refined = if method == CropMethod::FullPage {
        area
    } else {
        refine(area, image, words)
    };
    let margin_px = (margin_mm.max(0.0) / 25.4 * dpi as f32).round() as i64;
    let rect = refined.padded(margin_px, bounds);
    CropResult {
        rect,
        method,
        confidence: base_confidence,
    }
}

fn aspect_fit(aspect: f32) -> f32 {
    let target = if aspect >= 1.0 { 1.5 } else { 2.0 / 3.0 };
    0.4 / (0.05 + (aspect - target).abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn white(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]))
    }

    fn fill(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32) {
        for yy in y..(y + h).min(img.height()) {
            for xx in x..(x + w).min(img.width()) {
                img.put_pixel(xx, yy, Rgba([0, 0, 0, 255]));
            }
        }
    }

    #[test]
    fn gap_detection_finds_widest_band() {
        let profile: Vec<u32> = (0..100)
            .map(|i| if (40..60).contains(&i) { 0 } else { 10 })
            .collect();
        let gap = find_gap(&profile, 0.2, 0.9, 0.02).unwrap();
        assert_eq!(gap.start, 40);
        assert_eq!(gap.end, 60);
    }

    #[test]
    fn detects_label_on_right_side() {
        let mut img = white(1400, 1000);
        // Receipt on the left, label on the right, whitespace band in between.
        fill(&mut img, 80, 80, 480, 840);
        fill(&mut img, 890, 80, 430, 840);
        let result = detect_crop(&img, &[], 0.0, 203);
        assert_eq!(result.method, CropMethod::RightSideGap);
        assert!(
            result.rect.x >= 850 && result.rect.x <= 900,
            "{:?}",
            result.rect
        );
        assert!(result.rect.right() > 1300);
    }

    #[test]
    fn detects_label_at_top_of_a4_portrait() {
        let mut img = white(1000, 1400);
        fill(&mut img, 60, 100, 880, 420); // label
        fill(&mut img, 60, 620, 880, 700); // receipt
        let result = detect_crop(&img, &[], 0.0, 203);
        assert_eq!(result.method, CropMethod::TopSideGap);
        assert!(result.rect.y <= 100, "{:?}", result.rect);
        assert!(result.rect.bottom() >= 500 && result.rect.bottom() <= 620);
    }

    #[test]
    fn full_page_label_is_not_cropped() {
        let mut img = white(600, 900);
        fill(&mut img, 40, 40, 520, 820);
        let result = detect_crop(&img, &[], 0.0, 203);
        assert_eq!(result.method, CropMethod::FullPage);
        assert_eq!(result.rect, Rect::new(0, 0, 600, 900));
    }

    #[test]
    fn margin_is_applied_in_millimetres() {
        let img = white(1000, 1400);
        let without = detect_crop(&img, &[], 0.0, 200);
        let with = detect_crop(&img, &[], 10.0, 200);
        // 10 mm at 200 dpi ~= 79 px on each side, clamped to the page.
        assert!(with.rect.width >= without.rect.width);
        assert!(with.rect.height >= without.rect.height);
        assert!(with.rect.x <= without.rect.x);
    }

    #[test]
    fn blank_page_uses_right_half_fallback() {
        let img = white(1000, 800);
        let result = detect_crop(&img, &[], 0.0, 200);
        assert_eq!(result.method, CropMethod::EmptyPage);
        assert_eq!(result.rect, Rect::new(500, 0, 500, 800));
    }

    #[test]
    fn words_can_refine_the_crop() {
        let mut img = white(1000, 1400);
        fill(&mut img, 700, 150, 250, 1100);
        let words = vec![TextBox::new(
            "DE".to_owned(),
            RectF::from_edges(720.0, 170.0, 950.0, 1250.0),
        )];
        let result = detect_crop(&img, &words, 0.0, 203);
        assert!(result.rect.x >= 680, "{:?}", result.rect);
        assert!(result.rect.right() <= 970);
    }
}
