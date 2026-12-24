use super::*;

#[test]
fn identical_frames_report_no_change() {
    let frame = vec![90u8; 64 * 40 * 4];
    let diff = diff_bgra_frames((&frame, 64, 40), (&frame, 64, 40), DEFAULT_LUMA_THRESHOLD);
    assert!(!diff.changed);
    assert_eq!(diff.changed_cells, 0);
    assert!(diff.changed_rect.is_none());
}

#[test]
fn small_luma_jitter_within_threshold_is_ignored() {
    let before = vec![100u8; 64 * 40 * 4];
    let after = vec![105u8; 64 * 40 * 4];
    let diff = diff_bgra_frames((&before, 64, 40), (&after, 64, 40), DEFAULT_LUMA_THRESHOLD);
    assert!(!diff.changed);
}

#[test]
fn localized_change_reports_bounded_dirty_rect() {
    let before = vec![20u8; 256 * 160 * 4];
    let mut after = before.clone();
    for y in 40..60 {
        for x in 100..120 {
            let offset = (y * 256 + x) * 4;
            after[offset] = 240;
            after[offset + 1] = 240;
            after[offset + 2] = 240;
            after[offset + 3] = 255;
        }
    }
    let diff = diff_bgra_frames(
        (&before, 256, 160),
        (&after, 256, 160),
        DEFAULT_LUMA_THRESHOLD,
    );
    assert!(diff.changed);
    assert_eq!(diff.changed_cells, 400);
    assert_eq!(
        diff.changed_rect,
        Some(Rect {
            x: 100.0,
            y: 40.0,
            width: 20.0,
            height: 20.0,
        })
    );
}

#[test]
fn dimension_mismatch_reports_full_after_frame_changed() {
    let before = vec![0u8; 10 * 10 * 4];
    let after = vec![0u8; 20 * 15 * 4];
    let diff = diff_bgra_frames((&before, 10, 10), (&after, 20, 15), DEFAULT_LUMA_THRESHOLD);
    assert!(diff.changed);
    assert_eq!(diff.changed_cells, diff.total_cells);
    assert_eq!(
        diff.changed_rect,
        Some(Rect {
            x: 0.0,
            y: 0.0,
            width: 20.0,
            height: 15.0,
        })
    );
}
