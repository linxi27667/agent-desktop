use crate::{
    AppError, MouseButton, MouseEvent, MouseEventKind, Point, adapter::PlatformAdapter,
    commands::operation_response::operation_response, context::CommandContext,
};
use serde_json::{Value, json};

pub struct MouseWheelArgs {
    pub x: f64,
    pub y: f64,
    pub dy: f64,
    pub dx: f64,
    pub modifiers: Vec<crate::Modifier>,
    pub delivery: crate::PointerDeliveryOptions,
}

pub fn execute(
    args: MouseWheelArgs,
    adapter: &dyn PlatformAdapter,
    context: &CommandContext,
) -> Result<Value, AppError> {
    if !args.x.is_finite() || !args.y.is_finite() || !args.dx.is_finite() || !args.dy.is_finite() {
        return Err(AppError::invalid_input(
            "mouse-wheel coordinates and line deltas must be finite numbers",
        ));
    }
    let point = Point {
        x: args.x,
        y: args.y,
    };
    point.validate()?;
    let event = MouseEvent {
        kind: MouseEventKind::Wheel {
            delta_x: args.dx,
            delta_y: args.dy,
        },
        point: point.clone(),
        button: MouseButton::Left,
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
        crate::commands::point_resolve::require_cursor_policy(context, "mouse-wheel")?;
        crate::commands::point_resolve::require_pointer_capability(adapter)?;
        let _cursor = crate::cursor_overlay::hold_cursor(context, deadline);
        let lease = crate::commands::helpers::acquire_interaction_lease(adapter)?;
        crate::cursor_overlay::dispatch_mouse_event_with_cursor(
            adapter, context, event, false, &lease,
        )?
    };
    let mut payload = operation_response(&report, json!({ "dy": args.dy, "dx": args.dx }))?;
    if let Some(before_patch) = before.as_deref() {
        super::pointer_verify::attach_visual_delta(
            &mut payload,
            adapter,
            before_patch,
            point.clone(),
            true,
        )?;
    }
    Ok(payload)
}

#[cfg(test)]
#[path = "mouse_wheel_tests.rs"]
mod tests;
