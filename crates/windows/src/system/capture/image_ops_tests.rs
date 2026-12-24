use super::*;

#[test]
fn screen_rect_converts_negative_origin_and_clamps_to_image() {
    let rect = Rect {
        x: -100.0,
        y: 20.0,
        width: 250.0,
        height: 40.0,
    };
    let pixel = screen_rect_to_pixel_rect(rect, (-120, 10), (200, 100)).expect("clamped rect");
    assert_eq!(
        pixel,
        PixelRect {
            x: 20,
            y: 10,
            width: 180,
            height: 40,
        }
    );
}

#[test]
fn screen_rect_rejects_empty_non_finite_and_off_image_rects() {
    assert!(
        screen_rect_to_pixel_rect(
            Rect {
                x: f64::NAN,
                y: 0.0,
                width: 10.0,
                height: 10.0
            },
            (0, 0),
            (100, 100)
        )
        .is_none()
    );
    assert!(
        screen_rect_to_pixel_rect(
            Rect {
                x: 200.0,
                y: 0.0,
                width: 10.0,
                height: 10.0
            },
            (0, 0),
            (100, 100)
        )
        .is_none()
    );
}

#[test]
fn black_out_rects_paints_only_target_region_opaque_black() {
    let mut pixels = vec![200u8; 4 * 4 * 4];
    black_out_rects(
        &mut pixels,
        4,
        4,
        &[PixelRect {
            x: 1,
            y: 1,
            width: 2,
            height: 1,
        }],
    );
    let at = |x: usize, y: usize| {
        let i = (y * 4 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(0, 0), [200, 200, 200, 200]);
    assert_eq!(at(1, 1), [0, 0, 0, 255]);
    assert_eq!(at(2, 1), [0, 0, 0, 255]);
    assert_eq!(at(3, 1), [200, 200, 200, 200]);
}

#[test]
fn downscale_preserves_aspect_and_updates_scale_factor_without_upscaling() {
    let frame = RawBgraFrame {
        pixels: vec![128u8; 200 * 100 * 4],
        width: 200,
        height: 100,
        scale_factor: 2.0,
        screen_origin: (10, 20),
    };
    let same = downscale_bgra_max_edge(frame.clone(), 300);
    assert_eq!((same.width, same.height), (200, 100));
    assert_eq!(same.scale_factor, 2.0);

    let shrunk = downscale_bgra_max_edge(frame, 100);
    assert_eq!((shrunk.width, shrunk.height), (100, 50));
    assert!((shrunk.scale_factor - 1.0).abs() < 1e-6);
    assert_eq!(shrunk.screen_origin, (10, 20));
}
