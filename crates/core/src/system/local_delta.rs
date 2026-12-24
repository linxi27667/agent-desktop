//! Local patch luma-delta and vertical scroll-shift estimator.

use crate::VisualDelta;

const LUMA_THRESHOLD: u8 = 8;
const MIN_CHANGED_PIXELS: usize = 12;
const MIN_CHANGED_RATIO: f64 = 0.005;
const SCROLL_COLUMNS: usize = 8;
const MAX_SCROLL_SHIFT: i32 = 48;

pub fn analyze_local_delta(
    before_bgra: &[u8],
    after_bgra: &[u8],
    patch_size: u32,
    check_scroll: bool,
) -> VisualDelta {
    let pixel_count = (patch_size as usize).saturating_mul(patch_size as usize);
    let byte_len = pixel_count.saturating_mul(4);
    if pixel_count == 0 || before_bgra.len() < byte_len || after_bgra.len() < byte_len {
        return VisualDelta {
            changed: false,
            changed_ratio: 0.0,
            estimated_scroll_dy_px: None,
            patch_size,
            elapsed_ms: 0,
        };
    }

    let mut changed_pixels = 0usize;
    for idx in 0..pixel_count {
        let off = idx * 4;
        let b_luma = luma(before_bgra, off);
        let a_luma = luma(after_bgra, off);
        if b_luma.abs_diff(a_luma) > LUMA_THRESHOLD {
            changed_pixels += 1;
        }
    }
    let changed_ratio = changed_pixels as f64 / pixel_count as f64;
    let changed = changed_pixels >= MIN_CHANGED_PIXELS && changed_ratio >= MIN_CHANGED_RATIO;
    let estimated_scroll_dy_px = if changed && check_scroll && patch_size >= 32 {
        estimate_vertical_shift(before_bgra, after_bgra, patch_size as usize)
    } else {
        None
    };

    VisualDelta {
        changed,
        changed_ratio,
        estimated_scroll_dy_px,
        patch_size,
        elapsed_ms: 0,
    }
}

fn luma(bgra: &[u8], off: usize) -> u8 {
    let b = u32::from(bgra[off]);
    let g = u32::from(bgra[off + 1]);
    let r = u32::from(bgra[off + 2]);
    ((b * 29 + g * 150 + r * 77) >> 8) as u8
}

fn estimate_vertical_shift(before: &[u8], after: &[u8], size: usize) -> Option<i32> {
    let before_cols = sample_blurred_columns(before, size);
    let after_cols = sample_blurred_columns(after, size);
    let shift_bound = MAX_SCROLL_SHIFT.min((size / 3) as i32);
    let zero_sad = shift_sad(&before_cols, &after_cols, size, 0)?;
    if zero_sad == 0 {
        return None;
    }

    let mut best_dy = 0i32;
    let mut best_sad = zero_sad;
    for dy in -shift_bound..=shift_bound {
        if dy == 0 {
            continue;
        }
        if let Some(sad) = shift_sad(&before_cols, &after_cols, size, dy)
            && sad < best_sad
        {
            best_sad = sad;
            best_dy = dy;
        }
    }
    let improved = (best_sad as f64) <= (zero_sad as f64) * 0.75;
    let strong_match = (best_sad as f64) <= 32.0;
    (best_dy != 0 && improved && strong_match).then_some(best_dy)
}

fn sample_blurred_columns(bgra: &[u8], size: usize) -> Vec<Vec<u8>> {
    let stride = size * 4;
    (0..SCROLL_COLUMNS)
        .map(|col_idx| {
            let x = ((col_idx * 2 + 1) * size) / (SCROLL_COLUMNS * 2);
            let x = x.min(size - 1);
            (0..size)
                .map(|y| {
                    let y0 = y.saturating_sub(1);
                    let y1 = (y + 1).min(size - 1);
                    let mut sum = 0u32;
                    let mut count = 0u32;
                    for sy in y0..=y1 {
                        sum += u32::from(luma(bgra, sy * stride + x * 4));
                        count += 1;
                    }
                    (sum / count) as u8
                })
                .collect()
        })
        .collect()
}

fn shift_sad(before_cols: &[Vec<u8>], after_cols: &[Vec<u8>], size: usize, dy: i32) -> Option<u32> {
    let mut total = 0u64;
    let mut count = 0u64;
    let start_y = 0i32.max(-dy);
    let end_y = (size as i32).min(size as i32 - dy);
    if end_y <= start_y + 8 {
        return None;
    }
    for (b_col, a_col) in before_cols.iter().zip(after_cols.iter()) {
        for y in start_y..end_y {
            let b = b_col[y as usize];
            let a = a_col[(y + dy) as usize];
            total += u64::from(b.abs_diff(a));
            count += 1;
        }
    }
    (count > 0).then_some((total / count) as u32)
}

#[cfg(test)]
#[path = "local_delta_tests.rs"]
mod tests;
