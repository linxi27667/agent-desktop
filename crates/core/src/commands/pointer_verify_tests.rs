use super::*;
use crate::adapter::{ActionOps, InputOps, ObservationOps, SystemOps};
use crate::{CommandContext, MouseButton, ProcessId, WindowInfo};
use std::sync::atomic::{AtomicUsize, Ordering};

struct BackgroundVerifyAdapter {
    posted: AtomicUsize,
    patches: AtomicUsize,
    change_after_first: bool,
    windows: Vec<WindowInfo>,
}

impl ObservationOps for BackgroundVerifyAdapter {
    fn list_windows(
        &self,
        _filter: &WindowFilter,
        _deadline: Deadline,
    ) -> Result<Vec<WindowInfo>, AdapterError> {
        Ok(self.windows.clone())
    }
}

impl ActionOps for BackgroundVerifyAdapter {}
impl SystemOps for BackgroundVerifyAdapter {}

impl InputOps for BackgroundVerifyAdapter {
    fn post_background_mouse(
        &self,
        _window: &WindowInfo,
        _event: MouseEvent,
        _deadline: Deadline,
    ) -> Result<OperationReport, AdapterError> {
        self.posted.fetch_add(1, Ordering::SeqCst);
        Ok(OperationReport::delivered_unverified(
            "background-post",
            crate::OperationTarget::Pointer {
                point: Point { x: 40.0, y: 50.0 },
            },
        ))
    }

    fn capture_local_patch(
        &self,
        _center: Point,
        patch_size: u32,
        _deadline: Deadline,
    ) -> Result<Vec<u8>, AdapterError> {
        let call = self.patches.fetch_add(1, Ordering::SeqCst);
        let fill = if self.change_after_first && call > 0 {
            240u8
        } else {
            40u8
        };
        Ok(vec![
            fill;
            (patch_size as usize) * (patch_size as usize) * 4
        ])
    }
}

fn sample_window() -> WindowInfo {
    WindowInfo {
        id: "w-10".into(),
        title: "Fixture".into(),
        app: "Fixture".into(),
        pid: ProcessId::new(100),
        process_instance: Some("inst-100".into()),
        bounds: None,
        state: Default::default(),
    }
}

#[test]
fn background_click_runs_headlessly_and_reports_visual_delta() {
    let adapter = BackgroundVerifyAdapter {
        posted: AtomicUsize::new(0),
        patches: AtomicUsize::new(0),
        change_after_first: true,
        windows: vec![sample_window()],
    };
    let output = crate::commands::mouse_click::execute(
        crate::commands::mouse_click::MouseClickArgs {
            x: 40.0,
            y: 50.0,
            button: MouseButton::Left,
            count: 1,
            modifiers: Vec::new(),
            delivery: crate::PointerDeliveryOptions {
                window_id: Some("w-10".into()),
                background_post: true,
                verify_visual: true,
            },
        },
        &adapter,
        &CommandContext::default(),
    )
    .expect("background click succeeds headlessly");

    assert_eq!(adapter.posted.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.patches.load(Ordering::SeqCst), 2);
    assert_eq!(output["visual_delta"]["changed"], true);
    assert!(output.get("hint").is_none());
}

#[test]
fn background_click_without_change_emits_no_visible_change_hint() {
    let adapter = BackgroundVerifyAdapter {
        posted: AtomicUsize::new(0),
        patches: AtomicUsize::new(0),
        change_after_first: false,
        windows: vec![sample_window()],
    };
    let output = crate::commands::mouse_click::execute(
        crate::commands::mouse_click::MouseClickArgs {
            x: 40.0,
            y: 50.0,
            button: MouseButton::Left,
            count: 1,
            modifiers: Vec::new(),
            delivery: crate::PointerDeliveryOptions {
                window_id: Some("w-10".into()),
                background_post: true,
                verify_visual: true,
            },
        },
        &adapter,
        &CommandContext::default(),
    )
    .expect("background click succeeds");

    assert_eq!(output["visual_delta"]["changed"], false);
    assert_eq!(output["hint"], "no_visible_change");
}

#[test]
fn background_click_rejects_modifiers_and_missing_window_id() {
    let adapter = BackgroundVerifyAdapter {
        posted: AtomicUsize::new(0),
        patches: AtomicUsize::new(0),
        change_after_first: false,
        windows: vec![sample_window()],
    };
    let err_no_win = crate::commands::mouse_click::execute(
        crate::commands::mouse_click::MouseClickArgs {
            x: 1.0,
            y: 2.0,
            button: MouseButton::Left,
            count: 1,
            modifiers: Vec::new(),
            delivery: crate::PointerDeliveryOptions {
                window_id: None,
                background_post: true,
                verify_visual: false,
            },
        },
        &adapter,
        &CommandContext::default(),
    )
    .expect_err("missing window_id fails");
    assert_eq!(err_no_win.code(), "INVALID_ARGS");

    let err_mod = crate::commands::mouse_click::execute(
        crate::commands::mouse_click::MouseClickArgs {
            x: 1.0,
            y: 2.0,
            button: MouseButton::Left,
            count: 1,
            modifiers: vec![crate::Modifier::Ctrl],
            delivery: crate::PointerDeliveryOptions {
                window_id: Some("w-10".into()),
                background_post: true,
                verify_visual: false,
            },
        },
        &adapter,
        &CommandContext::default(),
    )
    .expect_err("modifiers fail");
    assert_eq!(err_mod.code(), "INVALID_ARGS");
    assert_eq!(adapter.posted.load(Ordering::SeqCst), 0);
}
