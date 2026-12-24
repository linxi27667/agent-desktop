//! Fixed 256x160 luma-grid frame gating for zero-LLM visual change detection.

use agent_desktop_core::{AdapterError, Deadline, ImageDiff, Rect};

pub(crate) const FRAME_GRID_COLS: u32 = 256;
pub(crate) const FRAME_GRID_ROWS: u32 = 160;
pub(crate) const DEFAULT_LUMA_THRESHOLD: u8 = 6;

pub(crate) fn sample_luma_grid(bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let cols = FRAME_GRID_COLS as usize;
    let rows = FRAME_GRID_ROWS as usize;
    let stride = (width as usize) * 4;
    let mut out = vec![0u8; cols * rows];
    let xs: Vec<usize> = (0..cols)
        .map(|c| {
            (((c as u64 * u64::from(width) + u64::from(width) / 2) / cols as u64)
                .min(u64::from(width - 1)) as usize)
                * 4
        })
        .collect();
    for r in 0..rows {
        let sy = (((r as u64 * u64::from(height) + u64::from(height) / 2) / rows as u64)
            .min(u64::from(height - 1))) as usize;
        let row_offset = sy * stride;
        for (c, &x_offset) in xs.iter().enumerate() {
            let offset = row_offset + x_offset;
            let b = u32::from(bgra[offset]);
            let g = u32::from(bgra[offset + 1]);
            let red = u32::from(bgra[offset + 2]);
            out[r * cols + c] = ((b * 29 + g * 150 + red * 77) >> 8) as u8;
        }
    }
    out
}

pub(crate) fn diff_bgra_frames(
    before: (&[u8], u32, u32),
    after: (&[u8], u32, u32),
    threshold: u8,
) -> ImageDiff {
    let total_cells = FRAME_GRID_COLS * FRAME_GRID_ROWS;
    if before.1 != after.1 || before.2 != after.2 {
        return ImageDiff {
            changed: true,
            changed_rect: (after.1 > 0 && after.2 > 0).then_some(Rect {
                x: 0.0,
                y: 0.0,
                width: f64::from(after.1),
                height: f64::from(after.2),
            }),
            changed_cells: total_cells,
            total_cells,
        };
    }
    let (width, height) = (after.1, after.2);
    if width == 0 || height == 0 {
        return ImageDiff {
            changed: false,
            changed_rect: None,
            changed_cells: 0,
            total_cells,
        };
    }
    let before_grid = sample_luma_grid(before.0, width, height);
    let after_grid = sample_luma_grid(after.0, width, height);
    diff_grids(&before_grid, &after_grid, (width, height), threshold)
}

fn diff_grids(before: &[u8], after: &[u8], size: (u32, u32), threshold: u8) -> ImageDiff {
    let cols = FRAME_GRID_COLS as usize;
    let rows = FRAME_GRID_ROWS as usize;
    let total_cells = FRAME_GRID_COLS * FRAME_GRID_ROWS;
    let mut changed_cells = 0u32;
    let mut min_c = cols;
    let mut max_c = 0usize;
    let mut min_r = rows;
    let mut max_r = 0usize;

    for r in 0..rows {
        let row = r * cols;
        for c in 0..cols {
            let idx = row + c;
            if before[idx].abs_diff(after[idx]) > threshold {
                changed_cells += 1;
                min_c = min_c.min(c);
                max_c = max_c.max(c);
                min_r = min_r.min(r);
                max_r = max_r.max(r);
            }
        }
    }
    if changed_cells == 0 {
        return ImageDiff {
            changed: false,
            changed_rect: None,
            changed_cells: 0,
            total_cells,
        };
    }
    let (width, height) = size;
    let x0 = (u64::from(min_c as u32) * u64::from(width)) / u64::from(FRAME_GRID_COLS);
    let y0 = (u64::from(min_r as u32) * u64::from(height)) / u64::from(FRAME_GRID_ROWS);
    let x1 = ((u64::from(max_c as u32 + 1) * u64::from(width)) / u64::from(FRAME_GRID_COLS))
        .min(u64::from(width))
        .max(x0 + 1);
    let y1 = ((u64::from(max_r as u32 + 1) * u64::from(height)) / u64::from(FRAME_GRID_ROWS))
        .min(u64::from(height))
        .max(y0 + 1);
    ImageDiff {
        changed: true,
        changed_rect: Some(Rect {
            x: x0 as f64,
            y: y0 as f64,
            width: (x1 - x0) as f64,
            height: (y1 - y0) as f64,
        }),
        changed_cells,
        total_cells,
    }
}

pub(crate) fn diff_encoded_images(
    before: &[u8],
    after: &[u8],
    deadline: Deadline,
) -> Result<ImageDiff, AdapterError> {
    let (b_pixels, b_w, b_h) = super::jpeg_codec::decode_image_to_bgra(before, deadline)?;
    let (a_pixels, a_w, a_h) = super::jpeg_codec::decode_image_to_bgra(after, deadline)?;
    Ok(diff_bgra_frames(
        (&b_pixels, b_w, b_h),
        (&a_pixels, a_w, a_h),
        DEFAULT_LUMA_THRESHOLD,
    ))
}

#[cfg(test)]
#[path = "frame_gate_tests.rs"]
mod tests;
