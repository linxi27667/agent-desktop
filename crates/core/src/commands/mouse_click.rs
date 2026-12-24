use crate::{
    AppError, Modifier, MouseButton, MouseEvent, MouseEventKind, Point,
    adapter::PlatformAdapter,
    commands::{
        operation_response::operation_response,
        point_resolve::{require_cursor_policy, require_pointer_capability},
    },
    context::CommandContext,
};
use serde_json::{Value, json};

pub struct MouseClickArgs {
    pub x: f64,
    pub y: f64,
    pub button: MouseButton,
    pub count: u32,
    pub modifiers: Vec<Modifier>,
    pub delivery: crate::PointerDeliveryOptions,
}

pub fn execute(
    args: MouseClickArgs,
    adapter: &dyn PlatformAdapter,
    context: &CommandContext,
) -> Result<Value, AppError> {
    crate::validate_mouse_click_count(args.count)?;
    let point = Point {
        x: args.x,
        y: args.y,
    };
    point.validate()?;
    let event = MouseEvent {
        kind: MouseEventKind::Click { count: args.count },
        point: point.clone(),
        button: args.button,
        modifiers: args.modifiers,
    };
    let deadline = crate::Deadline::standard()?;
    let before = if args.delivery.verify_visual {
        Some(super::pointer_verify::capture_before_patch(
            adapter,
            point.clone(),
            deadline,
        )?)
    } else {
        None
    };

    let report = if args.delivery.background_post {
        super::pointer_verify::dispatch_background_mouse(
            adapter,
            args.delivery.window_id.as_deref(),
            event,
            deadline,
        )?
    } else {
        require_cursor_policy(context, "mouse-click")?;
        require_pointer_capability(adapter)?;
        let _cursor = crate::cursor_overlay::hold_cursor(context, deadline);
        let lease = crate::commands::helpers::acquire_interaction_lease(adapter)?;
        crate::cursor_overlay::dispatch_mouse_event_with_cursor(
            adapter, context, event, true, &lease,
        )?
    };
    let mut payload = operation_response(
        &report,
        json!({ "x": args.x, "y": args.y, "count": args.count }),
    )?;
    if let Some(before_patch) = before.as_deref() {
        super::pointer_verify::attach_visual_delta(
            &mut payload,
            adapter,
            before_patch,
            point.clone(),
            false,
        )?;
    }
    Ok(payload)
}

#[cfg(test)]
#[path = "mouse_click_tests.rs"]
mod tests;
