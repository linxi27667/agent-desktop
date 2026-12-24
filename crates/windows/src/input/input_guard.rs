//! Input injection fingerprint, external modifier guard, and low-level
//! preemption hook for cooperative human takeover during multi-step batches.

use agent_desktop_core::{
    AdapterError, DeliverySemantics, ErrorCode, PreemptionEvent, PreemptionGuard,
};
use serde_json::json;

/// Tag stamped into `dwExtraInfo` on every `SendInput` event this crate emits
/// so the low-level preemption hook ignores the tool's own input.
pub(crate) const AGENT_DESKTOP_EVENT_TAG: usize = 0x4144_4553;

const MIN_POINTER_THRESHOLD_PX: u32 = 4;
const VK_ESCAPE: u32 = 0x1B;
const MONITORED_MODIFIER_VKS: &[u16] = &[0x10, 0x11, 0x12, 0x5B, 0x5C];

/// Pure state machine classifying raw pointer and keyboard events into either
/// tool-originated noise or a physical human takeover signal.
#[derive(Debug)]
pub(crate) struct PreemptionDetector {
    pointer_threshold_px: u32,
    anchor: Option<(i32, i32)>,
    triggered: Option<PreemptionEvent>,
}

impl PreemptionDetector {
    pub(crate) fn new(pointer_threshold_px: u32) -> Self {
        Self {
            pointer_threshold_px: pointer_threshold_px.max(MIN_POINTER_THRESHOLD_PX),
            anchor: None,
            triggered: None,
        }
    }

    pub(crate) fn triggered(&self) -> Option<PreemptionEvent> {
        self.triggered.clone()
    }

    pub(crate) fn feed_mouse_move(
        &mut self,
        x: i32,
        y: i32,
        extra_info: usize,
    ) -> Option<PreemptionEvent> {
        if extra_info == AGENT_DESKTOP_EVENT_TAG {
            return None;
        }
        if let Some(existing) = self.triggered.clone() {
            return Some(existing);
        }
        let Some((ax, ay)) = self.anchor else {
            self.anchor = Some((x, y));
            return None;
        };
        let dx = i64::from(x) - i64::from(ax);
        let dy = i64::from(y) - i64::from(ay);
        let limit = i64::from(self.pointer_threshold_px);
        if dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy)) > limit.saturating_mul(limit)
        {
            let event = PreemptionEvent {
                kind: "user_pointer_moved",
                detail: format!("pointer moved ({dx}, {dy}) px beyond {limit} px"),
            };
            self.triggered = Some(event.clone());
            return Some(event);
        }
        None
    }

    pub(crate) fn feed_mouse_button(&mut self, extra_info: usize) -> Option<PreemptionEvent> {
        if extra_info == AGENT_DESKTOP_EVENT_TAG {
            return None;
        }
        self.record("user_mouse_click", "physical mouse button pressed")
    }

    pub(crate) fn feed_key_down(&mut self, vk: u32, extra_info: usize) -> Option<PreemptionEvent> {
        if extra_info == AGENT_DESKTOP_EVENT_TAG {
            return None;
        }
        if vk == VK_ESCAPE {
            return self.record("user_escape", "Escape key pressed");
        }
        self.record(
            "user_key_pressed",
            &format!("virtual key 0x{vk:02X} pressed"),
        )
    }

    fn record(&mut self, kind: &'static str, detail: &str) -> Option<PreemptionEvent> {
        if let Some(existing) = self.triggered.clone() {
            return Some(existing);
        }
        let event = PreemptionEvent {
            kind,
            detail: detail.to_owned(),
        };
        self.triggered = Some(event.clone());
        Some(event)
    }
}

/// Refuses physical injection when the user is actively holding a modifier key
/// outside `allowed_vks`, preventing accidental shortcuts such as `Ctrl+W`.
pub(crate) fn check_user_modifier_interference(allowed_vks: &[u16]) -> Result<(), AdapterError> {
    for &vk in MONITORED_MODIFIER_VKS {
        if allowed_vks.contains(&vk) {
            continue;
        }
        if crate::input::keyboard::keyboard_send::key_is_down(vk) {
            return Err(AdapterError::new(
                ErrorCode::ActionFailed,
                format!("Physical input refused because modifier key 0x{vk:02X} is currently held"),
            )
            .with_suggestion("Release all held modifier keys (Ctrl/Shift/Alt/Win), then retry")
            .with_details(json!({
                "kind": "user_modifier_held",
                "vk": vk,
            }))
            .with_disposition(DeliverySemantics::not_delivered()));
        }
    }
    Ok(())
}

pub(crate) fn start_guard(
    pointer_threshold_px: u32,
) -> Result<Option<Box<dyn PreemptionGuard>>, AdapterError> {
    imp::start_guard(pointer_threshold_px)
}

#[cfg(all(target_os = "windows", not(test)))]
mod imp {
    use super::PreemptionDetector;
    use agent_desktop_core::{AdapterError, PreemptionEvent, PreemptionGuard};
    use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
    use std::thread::JoinHandle;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG,
        MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN,
        WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_XBUTTONDOWN,
    };

    type SharedDetector = Arc<Mutex<PreemptionDetector>>;

    static ACTIVE_DETECTOR: OnceLock<Mutex<Option<SharedDetector>>> = OnceLock::new();

    fn slot() -> &'static Mutex<Option<SharedDetector>> {
        ACTIVE_DETECTOR.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn start_guard(
        pointer_threshold_px: u32,
    ) -> Result<Option<Box<dyn PreemptionGuard>>, AdapterError> {
        let mut active = slot().lock().unwrap_or_else(PoisonError::into_inner);
        if active.is_some() {
            tracing::debug!("preemption guard already active; skipping duplicate hook");
            return Ok(None);
        }
        let detector = Arc::new(Mutex::new(PreemptionDetector::new(pointer_threshold_px)));
        *active = Some(Arc::clone(&detector));
        drop(active);

        let (ready_tx, ready_rx) = mpsc::channel::<Option<u32>>();
        let thread = std::thread::Builder::new()
            .name("agent-desktop-preempt-hook".into())
            .spawn(move || hook_thread_main(ready_tx));
        let handle = match thread {
            Ok(handle) => handle,
            Err(error) => {
                clear_slot();
                tracing::debug!(%error, "failed to spawn preemption hook thread");
                return Ok(None);
            }
        };

        match ready_rx.recv() {
            Ok(Some(thread_id)) => Ok(Some(Box::new(WindowsPreemptionGuard {
                detector,
                thread_id,
                handle: Some(handle),
            }))),
            _ => {
                let _ = handle.join();
                clear_slot();
                tracing::debug!("low-level preemption hook unavailable in this desktop session");
                Ok(None)
            }
        }
    }

    fn clear_slot() {
        let mut active = slot().lock().unwrap_or_else(PoisonError::into_inner);
        *active = None;
    }

    fn with_detector(f: impl FnOnce(&mut PreemptionDetector)) {
        let Ok(active) = slot().try_lock() else {
            return;
        };
        let Some(detector) = active.as_ref() else {
            return;
        };
        let Ok(mut guard) = detector.try_lock() else {
            return;
        };
        f(&mut guard);
    }

    unsafe extern "system" fn mouse_hook_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code == HC_ACTION as i32 && lparam != 0 {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            let msg = wparam as u32;
            match msg {
                WM_MOUSEMOVE => {
                    with_detector(|det| {
                        let _ = det.feed_mouse_move(info.pt.x, info.pt.y, info.dwExtraInfo);
                    });
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                    with_detector(|det| {
                        let _ = det.feed_mouse_button(info.dwExtraInfo);
                    });
                }
                _ => {}
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    unsafe extern "system" fn keyboard_hook_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code == HC_ACTION as i32 && lparam != 0 {
            let msg = wparam as u32;
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
                with_detector(|det| {
                    let _ = det.feed_key_down(info.vkCode, info.dwExtraInfo);
                });
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    fn hook_thread_main(ready_tx: mpsc::Sender<Option<u32>>) {
        let mouse_hook = unsafe {
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), std::ptr::null_mut(), 0)
        };
        let kb_hook = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(keyboard_hook_proc),
                std::ptr::null_mut(),
                0,
            )
        };
        if mouse_hook.is_null() && kb_hook.is_null() {
            let _ = ready_tx.send(None);
            return;
        }
        let thread_id = unsafe { GetCurrentThreadId() };
        let _ = ready_tx.send(Some(thread_id));

        let mut msg = MSG::default();
        loop {
            let status = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if status <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if !mouse_hook.is_null() {
            unsafe { UnhookWindowsHookEx(mouse_hook) };
        }
        if !kb_hook.is_null() {
            unsafe { UnhookWindowsHookEx(kb_hook) };
        }
    }

    struct WindowsPreemptionGuard {
        detector: SharedDetector,
        thread_id: u32,
        handle: Option<JoinHandle<()>>,
    }

    impl PreemptionGuard for WindowsPreemptionGuard {
        fn triggered(&self) -> Option<PreemptionEvent> {
            self.detector
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .triggered()
        }
    }

    impl Drop for WindowsPreemptionGuard {
        fn drop(&mut self) {
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
            clear_slot();
        }
    }
}

#[cfg(any(not(target_os = "windows"), test))]
mod imp {
    use agent_desktop_core::{AdapterError, PreemptionGuard};

    pub(super) fn start_guard(
        _pointer_threshold_px: u32,
    ) -> Result<Option<Box<dyn PreemptionGuard>>, AdapterError> {
        Ok(None)
    }
}

#[cfg(test)]
#[path = "input_guard_tests.rs"]
mod tests;
