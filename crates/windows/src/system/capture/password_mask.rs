//! Best-effort plus fail-closed password-field blackout for captured frames.
//!
//! If the currently focused UIA element belongs to the captured target and
//! reports `IsPassword == true`, its bounds must resolve to a blacked-out
//! pixel rect or capture fails closed. Other password fields discovered in a
//! bounded subtree scan are masked best-effort so zero-UIA windows still
//! capture fast without stalling.

use agent_desktop_core::{AdapterError, Deadline};

use super::capture_backend::CaptureSubject;
use super::image_ops::{PixelRect, screen_rect_to_pixel_rect};

#[cfg(all(target_os = "windows", not(test)))]
const MAX_PASSWORD_RECTS: usize = 32;
const MASK_BUDGET_MS: u64 = 150;

pub(crate) fn collect_password_rects(
    subject: CaptureSubject,
    origin: (i32, i32),
    img_size: (u32, u32),
    deadline: Deadline,
) -> Result<Vec<PixelRect>, AdapterError> {
    let capped = deadline.capped(std::time::Duration::from_millis(MASK_BUDGET_MS));
    if capped.is_expired() {
        return Ok(Vec::new());
    }
    imp::collect_password_rects(subject, origin, img_size, capped)
}

#[cfg(all(target_os = "windows", not(test)))]
mod imp {
    use super::{MAX_PASSWORD_RECTS, PixelRect, screen_rect_to_pixel_rect};
    use crate::system::capture::capture_backend::CaptureSubject;
    use crate::system::window::window_enum::WindowHandle;
    use agent_desktop_core::{AdapterError, Deadline, DeliverySemantics, ErrorCode, Rect};
    use uiautomation::types::{TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::{UIAutomation, UIElement};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    pub(super) fn collect_password_rects(
        subject: CaptureSubject,
        origin: (i32, i32),
        img_size: (u32, u32),
        deadline: Deadline,
    ) -> Result<Vec<PixelRect>, AdapterError> {
        let Ok(automation) = crate::tree::automation::automation_client() else {
            return Ok(Vec::new());
        };
        let target_hwnd = match subject {
            CaptureSubject::Window { handle, .. } => handle,
            CaptureSubject::Display { .. } => {
                let fg = unsafe { GetForegroundWindow() };
                if fg.is_null() {
                    return Ok(Vec::new());
                }
                fg
            }
        };
        if !crate::tree::automation::window_is_pumping(
            target_hwnd as isize,
            deadline.remaining_ms(),
        ) {
            return Ok(Vec::new());
        }

        let mut rects = Vec::new();
        if let Some(focused_rect) =
            focused_password_rect(&automation, target_hwnd, origin, img_size)?
        {
            rects.push(focused_rect);
        }
        if !deadline.is_expired() {
            collect_subtree_password_rects(&automation, target_hwnd, origin, img_size, &mut rects);
        }
        Ok(rects)
    }

    fn focused_password_rect(
        automation: &UIAutomation,
        target_hwnd: WindowHandle,
        origin: (i32, i32),
        img_size: (u32, u32),
    ) -> Result<Option<PixelRect>, AdapterError> {
        let Ok(focused) = automation.get_focused_element() else {
            return Ok(None);
        };
        if !focused.is_password().unwrap_or(false) {
            return Ok(None);
        }
        if !belongs_to_target(&focused, target_hwnd) {
            return Ok(None);
        }
        let raw_rect = element_rect(&focused).ok_or_else(fail_closed_mask_error)?;
        let pixel_rect = screen_rect_to_pixel_rect(raw_rect, origin, img_size)
            .ok_or_else(fail_closed_mask_error)?;
        Ok(Some(pixel_rect))
    }

    fn collect_subtree_password_rects(
        automation: &UIAutomation,
        target_hwnd: WindowHandle,
        origin: (i32, i32),
        img_size: (u32, u32),
        out: &mut Vec<PixelRect>,
    ) {
        let Ok(root) = automation.element_from_handle((target_hwnd as isize).into()) else {
            return;
        };
        let Ok(condition) =
            automation.create_property_condition(UIProperty::IsPassword, Variant::from(true), None)
        else {
            return;
        };
        let Ok(found) = root.find_all(TreeScope::Subtree, &condition) else {
            return;
        };
        for element in found.into_iter().take(MAX_PASSWORD_RECTS) {
            if out.len() >= MAX_PASSWORD_RECTS {
                break;
            }
            if let Some(raw_rect) = element_rect(&element)
                && let Some(pixel_rect) = screen_rect_to_pixel_rect(raw_rect, origin, img_size)
                && !out.contains(&pixel_rect)
            {
                out.push(pixel_rect);
            }
        }
    }

    fn belongs_to_target(element: &UIElement, target_hwnd: WindowHandle) -> bool {
        let mut target_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(target_hwnd, &mut target_pid);
        }
        if target_pid == 0 {
            return true;
        }
        let Ok(element_pid) = element.get_process_id() else {
            return true;
        };
        element_pid == target_pid
    }

    fn element_rect(element: &UIElement) -> Option<Rect> {
        let rect = element.get_bounding_rectangle().ok()?;
        let width = rect.get_right().saturating_sub(rect.get_left());
        let height = rect.get_bottom().saturating_sub(rect.get_top());
        if width <= 0 || height <= 0 {
            return None;
        }
        Some(Rect {
            x: f64::from(rect.get_left()),
            y: f64::from(rect.get_top()),
            width: f64::from(width),
            height: f64::from(height),
        })
    }

    fn fail_closed_mask_error() -> AdapterError {
        AdapterError::new(
            ErrorCode::ActionFailed,
            "Focused password field bounds could not be resolved for screenshot blackout",
        )
        .with_suggestion(
            "Focus a non-password field before capturing, or pass --no-mask-passwords explicitly",
        )
        .with_disposition(DeliverySemantics::not_delivered())
    }
}

#[cfg(any(not(target_os = "windows"), test))]
mod imp {
    use super::PixelRect;
    use crate::system::capture::capture_backend::CaptureSubject;
    use agent_desktop_core::{AdapterError, Deadline};

    pub(super) fn collect_password_rects(
        _subject: CaptureSubject,
        _origin: (i32, i32),
        _img_size: (u32, u32),
        _deadline: Deadline,
    ) -> Result<Vec<PixelRect>, AdapterError> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
#[path = "password_mask_tests.rs"]
mod tests;
