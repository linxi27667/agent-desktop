use super::*;
use agent_desktop_core::{Modifier, Point};

fn click_event(button: MouseButton, count: u32, modifiers: Vec<Modifier>) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Click { count },
        point: Point { x: 100.0, y: 200.0 },
        button,
        modifiers,
    }
}

#[test]
fn plans_left_right_and_double_click_pairs_in_client_coordinates() {
    let double = plan_background_messages(
        &click_event(MouseButton::Left, 2, vec![]),
        (12, 34),
        (100, 200),
    )
    .expect("double click plan");
    assert_eq!(double.len(), 4);
    assert_eq!(double[0].msg, WM_LBUTTONDOWN);
    assert_eq!(double[0].wparam, MK_LBUTTON);
    assert_eq!(double[1].msg, WM_LBUTTONUP);
    assert_eq!(double[0].lparam, pack_point(12, 34));

    let right = plan_background_messages(
        &click_event(MouseButton::Right, 1, vec![]),
        (5, 7),
        (100, 200),
    )
    .expect("right click plan");
    assert_eq!(right.len(), 2);
    assert_eq!(right[0].msg, WM_RBUTTONDOWN);
    assert_eq!(right[1].msg, WM_RBUTTONUP);
}

#[test]
fn refuses_modifiers_for_background_post() {
    let error = plan_background_messages(
        &click_event(MouseButton::Left, 1, vec![Modifier::Ctrl]),
        (10, 10),
        (100, 200),
    )
    .expect_err("modifiers must be refused");
    assert_eq!(error.code, ErrorCode::InvalidArgs);
    assert_eq!(error.disposition, DeliverySemantics::not_delivered());
}

#[test]
fn plans_wheel_messages_using_screen_coordinates_and_signed_deltas() {
    let event = MouseEvent {
        kind: MouseEventKind::Wheel {
            delta_x: 1.0,
            delta_y: -3.0,
        },
        point: Point { x: 300.0, y: 400.0 },
        button: MouseButton::Left,
        modifiers: vec![],
    };
    let msgs = plan_background_messages(&event, (10, 20), (300, 400)).expect("wheel plan");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].msg, WM_MOUSEWHEEL);
    assert_eq!(msgs[0].lparam, pack_point(300, 400));
    let y_delta = (msgs[0].wparam >> 16) as u16 as i16;
    assert_eq!(y_delta, -360);
    assert_eq!(msgs[1].msg, WM_MOUSEHWHEEL);
    let x_delta = (msgs[1].wparam >> 16) as u16 as i16;
    assert_eq!(x_delta, 120);
}
