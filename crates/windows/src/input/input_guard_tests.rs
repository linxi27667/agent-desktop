use super::*;

#[test]
fn ignores_events_carrying_the_agent_desktop_tag() {
    let mut detector = PreemptionDetector::new(10);

    assert!(
        detector
            .feed_mouse_move(0, 0, AGENT_DESKTOP_EVENT_TAG)
            .is_none()
    );
    assert!(
        detector
            .feed_mouse_move(500, 500, AGENT_DESKTOP_EVENT_TAG)
            .is_none()
    );
    assert!(
        detector
            .feed_mouse_button(AGENT_DESKTOP_EVENT_TAG)
            .is_none()
    );
    assert!(
        detector
            .feed_key_down(0x1B, AGENT_DESKTOP_EVENT_TAG)
            .is_none()
    );
    assert!(detector.triggered().is_none());
}

#[test]
fn pointer_drift_below_threshold_does_not_trigger_preemption() {
    let mut detector = PreemptionDetector::new(10);

    assert!(detector.feed_mouse_move(100, 100, 0).is_none());
    assert!(detector.feed_mouse_move(106, 108, 0).is_none());
    assert!(detector.triggered().is_none());
}

#[test]
fn pointer_drift_beyond_threshold_triggers_once_and_latches() {
    let mut detector = PreemptionDetector::new(10);

    assert!(detector.feed_mouse_move(100, 100, 0).is_none());
    let event = detector
        .feed_mouse_move(111, 100, 0)
        .expect("drift above threshold triggers takeover");
    assert_eq!(event.kind, "user_pointer_moved");
    assert_eq!(detector.feed_key_down(0x41, 0), Some(event.clone()));
    assert_eq!(detector.triggered(), Some(event));
}

#[test]
fn escape_and_clicks_trigger_distinct_preemption_kinds() {
    let mut click_detector = PreemptionDetector::new(10);
    let click = click_detector
        .feed_mouse_button(0)
        .expect("user click preempts");
    assert_eq!(click.kind, "user_mouse_click");

    let mut esc_detector = PreemptionDetector::new(10);
    let esc = esc_detector
        .feed_key_down(0x1B, 0)
        .expect("escape preempts");
    assert_eq!(esc.kind, "user_escape");
}

#[test]
fn minimum_pointer_threshold_clamps_to_four_pixels() {
    let mut detector = PreemptionDetector::new(0);

    assert!(detector.feed_mouse_move(10, 10, 0).is_none());
    assert!(detector.feed_mouse_move(14, 10, 0).is_none());
    assert_eq!(
        detector.feed_mouse_move(15, 10, 0).map(|e| e.kind),
        Some("user_pointer_moved")
    );
}

#[cfg(target_os = "windows")]
#[test]
fn modifier_interference_rejects_unallowed_held_modifier() {
    use crate::input::keyboard::keyboard_send::key_state_fake_sink as key_state;

    key_state::reset();
    assert!(check_user_modifier_interference(&[]).is_ok());

    key_state::set_down(0x11);
    let error = check_user_modifier_interference(&[])
        .expect_err("held Ctrl must refuse physical injection");
    assert_eq!(error.disposition, DeliverySemantics::not_delivered());
    assert_eq!(
        error.details.expect("details")["kind"],
        "user_modifier_held"
    );
    assert!(check_user_modifier_interference(&[0x11]).is_ok());
    key_state::reset();
}
