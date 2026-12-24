use super::*;

fn striped_patch(size: usize, offset_y: i32) -> Vec<u8> {
    let mut buf = vec![0u8; size * size * 4];
    for y in 0..size {
        let shifted = y as i32 - offset_y;
        let band = shifted.rem_euclid(48);
        let shade = match band {
            0..=7 => 230u8,
            8..=15 => 40u8,
            16..=23 => 175u8,
            24..=31 => 85u8,
            _ => 125u8,
        };
        let row_accent = ((shifted.div_euclid(48).rem_euclid(5)) * 12) as u8;
        let val = shade.saturating_add(row_accent);
        for x in 0..size {
            let off = (y * size + x) * 4;
            buf[off] = val;
            buf[off + 1] = val;
            buf[off + 2] = val;
            buf[off + 3] = 255;
        }
    }
    buf
}

#[test]
fn identical_and_tiny_blink_patches_report_no_change() {
    let before = vec![80u8; 64 * 64 * 4];
    assert!(!analyze_local_delta(&before, &before, 64, false).changed);

    let mut after = before.clone();
    for i in 0..4 {
        after[i * 4] = 255;
        after[i * 4 + 1] = 255;
        after[i * 4 + 2] = 255;
    }
    assert!(!analyze_local_delta(&before, &after, 64, false).changed);
}

#[test]
fn button_color_change_reports_changed_without_scroll_estimate() {
    let before = vec![60u8; 64 * 64 * 4];
    let mut after = before.clone();
    for y in 20..40 {
        for x in 20..40 {
            let off = (y * 64 + x) * 4;
            after[off] = 220;
            after[off + 1] = 180;
            after[off + 2] = 90;
        }
    }
    let delta = analyze_local_delta(&before, &after, 64, false);
    assert!(delta.changed);
    assert!(delta.changed_ratio > 0.05);
    assert_eq!(delta.estimated_scroll_dy_px, None);
}

#[test]
fn vertical_scroll_shift_estimates_positive_and_negative_delta() {
    let size = 160usize;
    let base = striped_patch(size, 0);
    let down = striped_patch(size, 18);
    let up = striped_patch(size, -24);

    let delta_down = analyze_local_delta(&base, &down, size as u32, true);
    assert!(delta_down.changed);
    let est_down = delta_down
        .estimated_scroll_dy_px
        .expect("positive shift detected");
    assert!((est_down - 18).abs() <= 1, "expected ~18 got {est_down}");

    let delta_up = analyze_local_delta(&base, &up, size as u32, true);
    assert!(delta_up.changed);
    let est_up = delta_up
        .estimated_scroll_dy_px
        .expect("negative shift detected");
    assert!((est_up + 24).abs() <= 1, "expected ~-24 got {est_up}");
}
