//! Pixel-space frame representation, password blackout, and aspect-preserving
//! area-average downscaling for captured BGRA buffers.

use agent_desktop_core::Rect;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBgraFrame {
    pub(crate) pixels: Vec<u8>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale_factor: f64,
    pub(crate) screen_origin: (i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PixelRect {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Converts a virtual-screen bounding rectangle into a clamped pixel rect
/// inside an image captured from `origin` with size `(img_w, img_h)`.
pub(crate) fn screen_rect_to_pixel_rect(
    rect: Rect,
    origin: (i32, i32),
    img_size: (u32, u32),
) -> Option<PixelRect> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return None;
    }
    let (img_w, img_h) = img_size;
    if img_w == 0 || img_h == 0 {
        return None;
    }
    let left = (rect.x - f64::from(origin.0)).floor();
    let top = (rect.y - f64::from(origin.1)).floor();
    let right = (rect.x + rect.width - f64::from(origin.0)).ceil();
    let bottom = (rect.y + rect.height - f64::from(origin.1)).ceil();

    let x0 = left.clamp(0.0, f64::from(img_w)) as u32;
    let y0 = top.clamp(0.0, f64::from(img_h)) as u32;
    let x1 = right.clamp(0.0, f64::from(img_w)) as u32;
    let y1 = bottom.clamp(0.0, f64::from(img_h)) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(PixelRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// Fills every supplied rectangle with opaque black (`[0, 0, 0, 255]` BGRA).
pub(crate) fn black_out_rects(pixels: &mut [u8], width: u32, height: u32, rects: &[PixelRect]) {
    let stride = match (width as usize).checked_mul(4) {
        Some(value) if value > 0 => value,
        _ => return,
    };
    let expected = match stride.checked_mul(height as usize) {
        Some(value) if pixels.len() >= value => value,
        _ => return,
    };
    let buf = &mut pixels[..expected];
    for rect in rects {
        let x0 = rect.x.min(width) as usize;
        let y0 = rect.y.min(height) as usize;
        let x1 = rect.x.saturating_add(rect.width).min(width) as usize;
        let y1 = rect.y.saturating_add(rect.height).min(height) as usize;
        for y in y0..y1 {
            let row = y * stride;
            for x in x0..x1 {
                let offset = row + x * 4;
                buf[offset] = 0;
                buf[offset + 1] = 0;
                buf[offset + 2] = 0;
                buf[offset + 3] = 255;
            }
        }
    }
}

/// Downscales `frame` with a box filter when its longer edge exceeds
/// `max_edge`, preserving aspect ratio and never upscaling.
pub(crate) fn downscale_bgra_max_edge(frame: RawBgraFrame, max_edge: u32) -> RawBgraFrame {
    let longest = frame.width.max(frame.height);
    if max_edge == 0 || longest <= max_edge || frame.width == 0 || frame.height == 0 {
        return frame;
    }
    let (new_w, new_h) = target_dimensions(frame.width, frame.height, max_edge);
    if new_w == frame.width && new_h == frame.height {
        return frame;
    }
    let pixels = box_filter_resize(&frame.pixels, (frame.width, frame.height), (new_w, new_h));
    let scale_factor = frame.scale_factor * (f64::from(new_w) / f64::from(frame.width));
    RawBgraFrame {
        pixels,
        width: new_w,
        height: new_h,
        scale_factor,
        screen_origin: frame.screen_origin,
    }
}

fn target_dimensions(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    if width >= height {
        let new_h = ((u64::from(height) * u64::from(max_edge)) / u64::from(width)).max(1) as u32;
        (max_edge, new_h)
    } else {
        let new_w = ((u64::from(width) * u64::from(max_edge)) / u64::from(height)).max(1) as u32;
        (new_w, max_edge)
    }
}

fn box_filter_resize(src: &[u8], src_size: (u32, u32), dst_size: (u32, u32)) -> Vec<u8> {
    let (sw, sh) = (src_size.0 as usize, src_size.1 as usize);
    let (dw, dh) = (dst_size.0 as usize, dst_size.1 as usize);
    let mut dst = vec![0u8; dw * dh * 4];
    for dy in 0..dh {
        let y0 = dy * sh / dh;
        let y1 = ((dy + 1) * sh).div_ceil(dh).min(sh).max(y0 + 1);
        for dx in 0..dw {
            let x0 = dx * sw / dw;
            let x1 = ((dx + 1) * sw).div_ceil(dw).min(sw).max(x0 + 1);
            let mut sums = [0u64; 4];
            let mut count = 0u64;
            for sy in y0..y1 {
                let row = sy * sw * 4;
                for sx in x0..x1 {
                    let off = row + sx * 4;
                    sums[0] += u64::from(src[off]);
                    sums[1] += u64::from(src[off + 1]);
                    sums[2] += u64::from(src[off + 2]);
                    sums[3] += u64::from(src[off + 3]);
                    count += 1;
                }
            }
            let out = (dy * dw + dx) * 4;
            dst[out] = (sums[0] / count) as u8;
            dst[out + 1] = (sums[1] / count) as u8;
            dst[out + 2] = (sums[2] / count) as u8;
            dst[out + 3] = (sums[3] / count) as u8;
        }
    }
    dst
}

#[cfg(test)]
#[path = "image_ops_tests.rs"]
mod tests;
