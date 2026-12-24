use crate::{
    AdapterError, AppError, Deadline, DeliverySemantics, ErrorCode, MouseEvent, OperationReport,
    Point, WindowInfo,
    adapter::{PlatformAdapter, WindowFilter},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub(crate) const PATCH_SIZE_PX: u32 = 160;
const VERIFY_SETTLE_DELAY: Duration = Duration::from_millis(100);

pub(crate) fn dispatch_background_mouse(
    adapter: &dyn PlatformAdapter,
    window_id: Option<&str>,
    event: MouseEvent,
    deadline: Deadline,
) -> Result<OperationReport, AppError> {
    let Some(window_id) = window_id else {
        return Err(AppError::invalid_input_with_suggestion(
            "--background-post requires --window-id",
            "Pass --window-id from list-windows when using --background-post.",
        ));
    };
    if !event.modifiers.is_empty() {
        return Err(AppError::invalid_input_with_suggestion(
            "--background-post does not support modifier keys",
            "Remove --modifiers or retry with --headed for modifier-assisted clicks or scrolls.",
        ));
    }
    let window = resolve_target_window(adapter, window_id, deadline)?;
    Ok(adapter.post_background_mouse(&window, event, deadline)?)
}

fn resolve_target_window(
    adapter: &dyn PlatformAdapter,
    window_id: &str,
    deadline: Deadline,
) -> Result<WindowInfo, AppError> {
    let filter = WindowFilter {
        focused_only: false,
        app: None,
    };
    let mut matches: Vec<WindowInfo> = adapter
        .list_windows(&filter, deadline)?
        .into_iter()
        .filter(|window| window.id == window_id)
        .collect();
    match matches.len() {
        0 => Err(AdapterError::new(
            ErrorCode::WindowNotFound,
            format!("Window '{window_id}' was not found"),
        )
        .with_suggestion("Run 'list-windows' to refresh window IDs, then retry.")
        .with_disposition(DeliverySemantics::not_delivered())
        .into()),
        1 => Ok(matches.swap_remove(0)),
        count => Err(AdapterError::ambiguous_target(format!(
            "Multiple windows matched id '{window_id}'"
        ))
        .with_details(json!({ "candidate_count": count }))
        .into()),
    }
}

pub(crate) fn capture_before_patch(
    adapter: &dyn PlatformAdapter,
    point: Point,
    deadline: Deadline,
) -> Result<Vec<u8>, AppError> {
    Ok(adapter.capture_local_patch(point, PATCH_SIZE_PX, deadline)?)
}

pub(crate) fn attach_visual_delta(
    payload: &mut Value,
    adapter: &dyn PlatformAdapter,
    before: &[u8],
    point: Point,
    check_scroll: bool,
) -> Result<(), AppError> {
    let started = Instant::now();
    let deadline = Deadline::standard()?;
    let settle = deadline.remaining_slice(VERIFY_SETTLE_DELAY)?;
    if !settle.is_zero() {
        std::thread::sleep(settle);
    }
    let after = adapter.capture_local_patch(point, PATCH_SIZE_PX, deadline)?;
    let mut delta = crate::analyze_local_delta(before, &after, PATCH_SIZE_PX, check_scroll);
    delta.elapsed_ms = started.elapsed().as_millis() as u64;
    let changed = delta.changed;
    payload["visual_delta"] = serde_json::to_value(&delta)?;
    if !changed {
        payload["hint"] = Value::String("no_visible_change".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "pointer_verify_tests.rs"]
mod tests;
