//! Set-of-Mark numbered pill renderer and UIA interactive control collector.

use agent_desktop_core::{Deadline, Rect, ScreenshotAnnotation};

use super::capture_backend::CaptureSubject;
use super::image_ops::{PixelRect, RawBgraFrame, screen_rect_to_pixel_rect};

#[cfg(all(target_os = "windows", not(test)))]
const MAX_ANNOTATIONS: usize = 48;
#[cfg(all(target_os = "windows", not(test)))]
const ANNOTATE_BUDGET_MS: u64 = 300;
const GLYPH_W: usize = 5;
const GLYPH_H: usize = 7;
const GLYPH_SCALE: usize = 2;

const DIGIT_BITMAPS: [[u8; GLYPH_H]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ],
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
    ],
    [
        0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
    ],
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ],
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ],
];

const OUTLINE_BGRA: [u8; 4] = [0x0B, 0xA5, 0xF5, 0xFF];
const PILL_FILL_BGRA: [u8; 4] = [0x2A, 0x17, 0x0F, 0xFF];
const TEXT_BGRA: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];

pub(crate) fn collect_annotations(
    subject: CaptureSubject,
    origin: (i32, i32),
    img_size: (u32, u32),
    deadline: Deadline,
) -> Vec<ScreenshotAnnotation> {
    imp::collect_annotations(subject, origin, img_size, deadline)
}

/// Draws crisp numbered badges and 2px outlines directly onto the final BGRA frame.
pub(crate) fn draw_annotations(
    frame: &mut RawBgraFrame,
    annotations: &[ScreenshotAnnotation],
    scale: (f64, f64),
) {
    let (sx, sy) = scale;
    let origin = frame.screen_origin;
    let img_size = (frame.width, frame.height);
    for item in annotations {
        let scaled = Rect {
            x: f64::from(origin.0) + (item.bounds.x - f64::from(origin.0)) * sx,
            y: f64::from(origin.1) + (item.bounds.y - f64::from(origin.1)) * sy,
            width: item.bounds.width * sx,
            height: item.bounds.height * sy,
        };
        let Some(rect) = screen_rect_to_pixel_rect(scaled, origin, img_size) else {
            continue;
        };
        draw_outline(frame, rect, OUTLINE_BGRA);
        draw_badge(frame, rect, item.id);
    }
}

fn set_px(frame: &mut RawBgraFrame, x: u32, y: u32, color: [u8; 4]) {
    if x >= frame.width || y >= frame.height {
        return;
    }
    let off = ((y as usize) * (frame.width as usize) + (x as usize)) * 4;
    if off + 4 <= frame.pixels.len() {
        frame.pixels[off..off + 4].copy_from_slice(&color);
    }
}

fn draw_outline(frame: &mut RawBgraFrame, rect: PixelRect, color: [u8; 4]) {
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x.saturating_add(rect.width).saturating_sub(1);
    let y1 = rect.y.saturating_add(rect.height).saturating_sub(1);
    for thick in 0..2u32 {
        let ty = y0.saturating_add(thick).min(y1);
        let by = y1.saturating_sub(thick).max(y0);
        for x in x0..=x1 {
            set_px(frame, x, ty, color);
            set_px(frame, x, by, color);
        }
        let lx = x0.saturating_add(thick).min(x1);
        let rx = x1.saturating_sub(thick).max(x0);
        for y in y0..=y1 {
            set_px(frame, lx, y, color);
            set_px(frame, rx, y, color);
        }
    }
}

fn draw_badge(frame: &mut RawBgraFrame, rect: PixelRect, id: u32) {
    let label = id.to_string();
    let digits: Vec<usize> = label
        .bytes()
        .filter_map(|b| b.is_ascii_digit().then_some((b - b'0') as usize))
        .collect();
    if digits.is_empty() {
        return;
    }
    let pad = 4u32;
    let char_adv = ((GLYPH_W + 1) * GLYPH_SCALE) as u32;
    let text_w = char_adv * digits.len() as u32 - GLYPH_SCALE as u32;
    let pill_w = text_w + pad * 2;
    let pill_h = (GLYPH_H * GLYPH_SCALE) as u32 + pad * 2;
    let px = rect.x.min(frame.width.saturating_sub(pill_w));
    let py = rect.y.min(frame.height.saturating_sub(pill_h));

    for dy in 0..pill_h {
        for dx in 0..pill_w {
            let is_border = dx == 0 || dy == 0 || dx + 1 == pill_w || dy + 1 == pill_h;
            set_px(
                frame,
                px + dx,
                py + dy,
                if is_border {
                    OUTLINE_BGRA
                } else {
                    PILL_FILL_BGRA
                },
            );
        }
    }
    let mut cursor_x = px + pad;
    let cursor_y = py + pad;
    for digit in digits {
        let bitmap = DIGIT_BITMAPS[digit];
        for (row_idx, row_bits) in bitmap.iter().enumerate() {
            for col_idx in 0..GLYPH_W {
                if (row_bits >> (GLYPH_W - 1 - col_idx)) & 1 == 1 {
                    for sy in 0..GLYPH_SCALE as u32 {
                        for sx in 0..GLYPH_SCALE as u32 {
                            set_px(
                                frame,
                                cursor_x + col_idx as u32 * GLYPH_SCALE as u32 + sx,
                                cursor_y + row_idx as u32 * GLYPH_SCALE as u32 + sy,
                                TEXT_BGRA,
                            );
                        }
                    }
                }
            }
        }
        cursor_x += char_adv;
    }
}

#[cfg(all(target_os = "windows", not(test)))]
mod imp {
    use super::{ANNOTATE_BUDGET_MS, MAX_ANNOTATIONS};
    use crate::system::capture::capture_backend::CaptureSubject;
    use crate::system::capture::image_ops::screen_rect_to_pixel_rect;
    use agent_desktop_core::{Deadline, Point, Rect, ScreenshotAnnotation};
    use uiautomation::controls::ControlType;
    use uiautomation::types::TreeScope;

    pub(super) fn collect_annotations(
        subject: CaptureSubject,
        origin: (i32, i32),
        img_size: (u32, u32),
        deadline: Deadline,
    ) -> Vec<ScreenshotAnnotation> {
        let CaptureSubject::Window { handle, .. } = subject else {
            return Vec::new();
        };
        let capped = deadline.capped(std::time::Duration::from_millis(ANNOTATE_BUDGET_MS));
        if capped.is_expired() {
            return Vec::new();
        }
        if !crate::tree::automation::window_is_pumping(handle as isize, capped.remaining_ms()) {
            return Vec::new();
        }
        let Ok(automation) = crate::tree::automation::automation_client() else {
            return Vec::new();
        };
        let Ok(root) = automation.element_from_handle((handle as isize).into()) else {
            return Vec::new();
        };
        let Ok(condition) = automation.create_true_condition() else {
            return Vec::new();
        };
        let Ok(elements) = root.find_all(TreeScope::Subtree, &condition) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for element in elements {
            if out.len() >= MAX_ANNOTATIONS || capped.is_expired() {
                break;
            }
            if element.is_password().unwrap_or(false)
                || element.is_offscreen().unwrap_or(false)
                || !element.is_enabled().unwrap_or(true)
            {
                continue;
            }
            let Ok(control_type) = element.get_control_type() else {
                continue;
            };
            let Some(role) = interactive_role(control_type) else {
                continue;
            };
            let Ok(rect) = element.get_bounding_rectangle() else {
                continue;
            };
            let width = rect.get_right().saturating_sub(rect.get_left());
            let height = rect.get_bottom().saturating_sub(rect.get_top());
            if !(8..=2000).contains(&width) || !(8..=1200).contains(&height) {
                continue;
            }
            let bounds = Rect {
                x: f64::from(rect.get_left()),
                y: f64::from(rect.get_top()),
                width: f64::from(width),
                height: f64::from(height),
            };
            if screen_rect_to_pixel_rect(bounds, origin, img_size).is_none() {
                continue;
            }
            let name = element.get_name().unwrap_or_default().trim().to_owned();
            if is_caption_chrome(&name) {
                continue;
            }
            let center = Point {
                x: bounds.x + bounds.width / 2.0,
                y: bounds.y + bounds.height / 2.0,
            };
            out.push(ScreenshotAnnotation {
                id: out.len() as u32 + 1,
                role: role.to_owned(),
                name,
                center,
                bounds,
            });
        }
        out
    }

    fn interactive_role(control_type: ControlType) -> Option<&'static str> {
        match control_type {
            ControlType::Button => Some("button"),
            ControlType::Edit => Some("textfield"),
            ControlType::CheckBox => Some("checkbox"),
            ControlType::RadioButton => Some("radio"),
            ControlType::TabItem => Some("tab"),
            ControlType::Hyperlink => Some("link"),
            ControlType::ComboBox => Some("combobox"),
            ControlType::MenuItem => Some("menuitem"),
            ControlType::ListItem => Some("listitem"),
            _ => None,
        }
    }

    fn is_caption_chrome(name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "minimize" | "maximize" | "restore" | "close" | "system" | "最小化" | "最大化" | "关闭"
        )
    }
}

#[cfg(any(not(target_os = "windows"), test))]
mod imp {
    use crate::system::capture::capture_backend::CaptureSubject;
    use agent_desktop_core::{Deadline, ScreenshotAnnotation};

    pub(super) fn collect_annotations(
        _subject: CaptureSubject,
        _origin: (i32, i32),
        _img_size: (u32, u32),
        _deadline: Deadline,
    ) -> Vec<ScreenshotAnnotation> {
        Vec::new()
    }
}

#[cfg(test)]
#[path = "annotate_tests.rs"]
mod tests;
