//! Background `PostMessageW` delivery for bare clicks and wheel events.
//!
//! Posts directly to the verified target window (or its matching child HWND
//! under the point) without moving the physical pointer or stealing focus.
//! Modifier-assisted input is refused because posted messages do not update
//! the OS keyboard state.

use agent_desktop_core::{
    AdapterError, Deadline, DeliverySemantics, ErrorCode, MouseButton, MouseEvent, MouseEventKind,
    OperationReport, OperationTarget, WindowInfo, validate_mouse_click_count,
};

const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MBUTTONUP: u32 = 0x0208;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSEHWHEEL: u32 = 0x020E;
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_MBUTTON: usize = 0x0010;
const WHEEL_DELTA: i32 = 120;
const MAX_LINES_PER_EVENT: i32 = 10;
const MAX_TOTAL_LINES: i32 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BackgroundMsg {
    pub(crate) msg: u32,
    pub(crate) wparam: usize,
    pub(crate) lparam: isize,
}

pub(crate) fn pack_point(x: i32, y: i32) -> isize {
    let lo = (x as i16) as u16 as usize;
    let hi = (y as i16) as u16 as usize;
    ((hi << 16) | lo) as isize
}

pub(crate) fn plan_background_messages(
    event: &MouseEvent,
    client_pt: (i32, i32),
    screen_pt: (i32, i32),
) -> Result<Vec<BackgroundMsg>, AdapterError> {
    if !event.modifiers.is_empty() {
        return Err(AdapterError::new(
            ErrorCode::InvalidArgs,
            "Background message posting does not support modifiers",
        )
        .with_suggestion("Retry with --headed when modifiers are required")
        .with_disposition(DeliverySemantics::not_delivered()));
    }
    match event.kind {
        MouseEventKind::Click { count } => {
            validate_mouse_click_count(count)?;
            let (down, up, mask) = match event.button {
                MouseButton::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON),
                MouseButton::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON),
                MouseButton::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, MK_MBUTTON),
            };
            let lparam = pack_point(client_pt.0, client_pt.1);
            let mut msgs = Vec::with_capacity(count as usize * 2);
            for _ in 0..count {
                msgs.push(BackgroundMsg {
                    msg: down,
                    wparam: mask,
                    lparam,
                });
                msgs.push(BackgroundMsg {
                    msg: up,
                    wparam: 0,
                    lparam,
                });
            }
            Ok(msgs)
        }
        MouseEventKind::Wheel { delta_x, delta_y } => {
            let y_chunks = signed_chunks(wheel_lines(delta_y)?)?;
            let x_chunks = signed_chunks(wheel_lines(delta_x)?)?;
            if y_chunks.is_empty() && x_chunks.is_empty() {
                return Err(AdapterError::new(
                    ErrorCode::InvalidArgs,
                    "Wheel delta must be non-zero",
                )
                .with_disposition(DeliverySemantics::not_delivered()));
            }
            let lparam = pack_point(screen_pt.0, screen_pt.1);
            let mut msgs = Vec::with_capacity(y_chunks.len() + x_chunks.len());
            for lines in y_chunks {
                let delta = (lines.saturating_mul(WHEEL_DELTA) as i16) as u16 as usize;
                msgs.push(BackgroundMsg {
                    msg: WM_MOUSEWHEEL,
                    wparam: delta << 16,
                    lparam,
                });
            }
            for lines in x_chunks {
                let delta = (lines.saturating_mul(WHEEL_DELTA) as i16) as u16 as usize;
                msgs.push(BackgroundMsg {
                    msg: WM_MOUSEHWHEEL,
                    wparam: delta << 16,
                    lparam,
                });
            }
            Ok(msgs)
        }
        _ => Err(AdapterError::new(
            ErrorCode::ActionNotSupported,
            "Background message posting supports click and wheel events only",
        )
        .with_disposition(DeliverySemantics::not_delivered())),
    }
}

fn wheel_lines(delta: f64) -> Result<i32, AdapterError> {
    if !delta.is_finite() || delta < f64::from(i32::MIN) || delta > f64::from(i32::MAX) {
        return Err(
            AdapterError::new(ErrorCode::InvalidArgs, "Wheel line delta must be finite")
                .with_disposition(DeliverySemantics::not_delivered()),
        );
    }
    let rounded = delta.round();
    if rounded == 0.0 && delta != 0.0 {
        return Ok(if delta.is_sign_positive() { 1 } else { -1 });
    }
    Ok(rounded as i32)
}

fn signed_chunks(value: i32) -> Result<Vec<i32>, AdapterError> {
    if value == 0 {
        return Ok(Vec::new());
    }
    if value.unsigned_abs() > MAX_TOTAL_LINES as u32 {
        return Err(AdapterError::new(
            ErrorCode::InvalidArgs,
            "Wheel delta must be within -1000..=1000 lines per axis",
        )
        .with_disposition(DeliverySemantics::not_delivered()));
    }
    let mut rem = value;
    let mut out = Vec::new();
    while rem != 0 {
        let step = rem.clamp(-MAX_LINES_PER_EVENT, MAX_LINES_PER_EVENT);
        out.push(step);
        rem -= step;
    }
    Ok(out)
}

pub(crate) fn post_background_mouse(
    window: &WindowInfo,
    event: MouseEvent,
    deadline: Deadline,
) -> Result<OperationReport, AdapterError> {
    imp::post_background_mouse(window, event, deadline)
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{OperationReport, OperationTarget, plan_background_messages};
    use crate::system::window::window_ops::parse_handle;
    use crate::system::window::window_resolve::resolve_window_strict;
    use agent_desktop_core::{AdapterError, Deadline, DeliverySemantics, ErrorCode, WindowInfo};
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, PostMessageW, WindowFromPoint,
    };

    pub(super) fn post_background_mouse(
        window: &WindowInfo,
        event: agent_desktop_core::MouseEvent,
        deadline: Deadline,
    ) -> Result<OperationReport, AdapterError> {
        deadline.ensure_remaining()?;
        event.point.validate()?;
        let verified = resolve_window_strict(window, deadline)?;
        let root_hwnd = parse_handle(&verified.id);
        if root_hwnd.is_null() {
            return Err(AdapterError::new(
                ErrorCode::InvalidArgs,
                "Target window id is not a valid HWND",
            )
            .with_disposition(DeliverySemantics::not_delivered()));
        }
        let screen_x = event.point.x.round() as i32;
        let screen_y = event.point.y.round() as i32;
        let target_hwnd = target_hwnd_for_point(root_hwnd, verified.pid.get(), screen_x, screen_y);
        let mut client_pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        if unsafe { ScreenToClient(target_hwnd, &mut client_pt) } == 0 {
            return Err(AdapterError::new(
                ErrorCode::ActionFailed,
                "ScreenToClient failed for background post target",
            )
            .with_disposition(DeliverySemantics::not_delivered()));
        }
        let msgs =
            plan_background_messages(&event, (client_pt.x, client_pt.y), (screen_x, screen_y))?;
        for (idx, msg) in msgs.iter().enumerate() {
            deadline.ensure_remaining().map_err(|error| {
                let disp = if idx == 0 {
                    DeliverySemantics::not_delivered()
                } else {
                    DeliverySemantics::delivered_unverified()
                };
                error.with_disposition(disp)
            })?;
            let ok = unsafe { PostMessageW(target_hwnd, msg.msg, msg.wparam, msg.lparam) };
            if ok == 0 {
                let disp = if idx == 0 {
                    DeliverySemantics::not_delivered()
                } else {
                    DeliverySemantics::delivered_unverified()
                };
                return Err(AdapterError::new(
                    ErrorCode::ActionFailed,
                    format!("PostMessageW failed for message 0x{:04X}", msg.msg),
                )
                .with_disposition(disp));
            }
        }
        Ok(OperationReport::delivered_unverified(
            "background-post",
            OperationTarget::Pointer { point: event.point },
        ))
    }

    fn target_hwnd_for_point(root: HWND, owner_pid: u32, x: i32, y: i32) -> HWND {
        let hit = unsafe { WindowFromPoint(POINT { x, y }) };
        if hit.is_null() {
            return root;
        }
        let mut hit_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hit, &mut hit_pid);
        }
        if hit_pid == owner_pid { hit } else { root }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use agent_desktop_core::{AdapterError, Deadline, MouseEvent, OperationReport, WindowInfo};

    pub(super) fn post_background_mouse(
        _window: &WindowInfo,
        _event: MouseEvent,
        _deadline: Deadline,
    ) -> Result<OperationReport, AdapterError> {
        Err(AdapterError::not_supported("post_background_mouse"))
    }
}

#[cfg(test)]
#[path = "background_post_tests.rs"]
mod tests;
