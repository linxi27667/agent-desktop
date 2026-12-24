use super::*;
use agent_desktop_core::Point;

#[test]
fn draws_numbered_pill_and_outline_onto_bgra_frame() {
    let mut frame = RawBgraFrame {
        pixels: vec![0x30u8; 200 * 120 * 4],
        width: 200,
        height: 120,
        scale_factor: 1.0,
        screen_origin: (0, 0),
    };
    let items = vec![ScreenshotAnnotation {
        id: 12,
        role: "button".into(),
        name: "OK".into(),
        center: Point { x: 80.0, y: 50.0 },
        bounds: Rect {
            x: 40.0,
            y: 30.0,
            width: 80.0,
            height: 40.0,
        },
    }];
    draw_annotations(&mut frame, &items, (1.0, 1.0));

    let border_off = ((30 * 200) + 40) * 4;
    assert_eq!(&frame.pixels[border_off..border_off + 4], &OUTLINE_BGRA);
    let inner_pill = ((38 * 200) + 44) * 4;
    let color = &frame.pixels[inner_pill..inner_pill + 4];
    assert!(
        color == PILL_FILL_BGRA || color == TEXT_BGRA,
        "expected badge interior pixel, got {color:?}"
    );
    let untouched = ((10 * 200) + 10) * 4;
    assert_eq!(&frame.pixels[untouched..untouched + 4], &[0x30; 4]);
}

#[test]
fn draw_annotations_handles_downscaled_frame_without_panicking() {
    let mut frame = RawBgraFrame {
        pixels: vec![0u8; 100 * 60 * 4],
        width: 100,
        height: 60,
        scale_factor: 0.5,
        screen_origin: (-100, 0),
    };
    let items = vec![ScreenshotAnnotation {
        id: 3,
        role: "textfield".into(),
        name: "Search".into(),
        center: Point { x: 0.0, y: 40.0 },
        bounds: Rect {
            x: -50.0,
            y: 20.0,
            width: 100.0,
            height: 40.0,
        },
    }];
    draw_annotations(&mut frame, &items, (0.5, 0.5));
    let outline_off = ((10 * 100) + 25) * 4;
    assert_eq!(&frame.pixels[outline_off..outline_off + 4], &OUTLINE_BGRA);
}
