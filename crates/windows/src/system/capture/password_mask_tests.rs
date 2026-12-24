use super::*;
use crate::system::capture::image_ops::{RawBgraFrame, black_out_rects};
use agent_desktop_core::Rect;

#[test]
fn screen_rect_masking_handles_multi_monitor_offsets() {
    let mut frame = RawBgraFrame {
        pixels: vec![250u8; 20 * 10 * 4],
        width: 20,
        height: 10,
        scale_factor: 1.0,
        screen_origin: (-100, 50),
    };
    let rect = screen_rect_to_pixel_rect(
        Rect {
            x: -95.0,
            y: 52.0,
            width: 5.0,
            height: 3.0,
        },
        frame.screen_origin,
        (frame.width, frame.height),
    )
    .expect("password rect maps inside frame");
    black_out_rects(&mut frame.pixels, frame.width, frame.height, &[rect]);
    let inside = ((2 * 20 + 5) * 4) as usize;
    assert_eq!(&frame.pixels[inside..inside + 4], &[0, 0, 0, 255]);
    let outside = (20 + 4) * 4;
    assert_eq!(&frame.pixels[outside..outside + 4], &[250, 250, 250, 250]);
}

#[test]
fn collect_password_rects_in_test_build_returns_empty_safely() {
    let deadline = Deadline::after(500).expect("deadline");
    let rects = collect_password_rects(
        CaptureSubject::Display { index: 0 },
        (0, 0),
        (100, 100),
        deadline,
    )
    .expect("safe empty result in unit test build");
    assert!(rects.is_empty());
}
