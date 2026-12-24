use crate::{
    AdapterError, AppError, Deadline, ErrorCode,
    adapter::{PlatformAdapter, ScreenshotTarget, WindowFilter},
    system::process_state::ProcessState,
};
use base64::Engine;
use serde_json::{Value, json};
use std::path::PathBuf;

const PROCESS_STATE_PROBE_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);
const MIN_MAX_EDGE: u32 = 64;
const MAX_MAX_EDGE: u32 = 16_384;

pub struct ScreenshotArgs {
    pub app: Option<String>,
    pub window_id: Option<String>,
    pub screen: Option<usize>,
    pub output_path: Option<PathBuf>,
    pub options: crate::ScreenshotOptions,
    pub diff_against: Option<PathBuf>,
}

pub fn execute(args: ScreenshotArgs, adapter: &dyn PlatformAdapter) -> Result<Value, AppError> {
    validate_options(&args.options)?;
    let deadline = crate::Deadline::standard()?;
    let target = resolve_target(&args, adapter, deadline)?;
    let (buf, annotations) = adapter.screenshot_annotated(target, args.options, deadline)?;
    let diff = match args.diff_against.as_deref() {
        Some(path) => Some(compute_diff(path, &buf.data, adapter, deadline)?),
        None => None,
    };

    let mut payload = if let Some(path) = args.output_path {
        crate::refs::write_user_file(&path, &buf.data)
            .map_err(|error| crate::refs::unwritable_output("the screenshot", &path, error))?;
        json!({
            "path": path.to_string_lossy(),
            "format": buf.format.as_str(),
            "width": buf.width,
            "height": buf.height,
            "scale_factor": buf.scale_factor
        })
    } else {
        let encoded = base64::engine::general_purpose::STANDARD.encode(&buf.data);
        json!({
            "data": encoded,
            "format": buf.format.as_str(),
            "width": buf.width,
            "height": buf.height,
            "scale_factor": buf.scale_factor
        })
    };
    if let Some(diff) = diff {
        payload["diff"] = diff;
    }
    if args.options.annotate {
        payload["annotations"] = serde_json::to_value(&annotations)?;
    }
    Ok(payload)
}

fn validate_options(options: &crate::ScreenshotOptions) -> Result<(), AppError> {
    if let Some(px) = options.max_edge
        && !(MIN_MAX_EDGE..=MAX_MAX_EDGE).contains(&px)
    {
        return Err(AppError::invalid_input_with_suggestion(
            format!("--max-edge must be between {MIN_MAX_EDGE} and {MAX_MAX_EDGE}"),
            "Pass a pixel edge length between 64 and 16384.",
        ));
    }
    Ok(())
}

fn compute_diff(
    prev_path: &std::path::Path,
    after_bytes: &[u8],
    adapter: &dyn PlatformAdapter,
    deadline: Deadline,
) -> Result<Value, AppError> {
    let metadata = std::fs::metadata(prev_path).map_err(|error| {
        AppError::invalid_input(format!(
            "Failed to read --diff-against image '{}': {error}",
            prev_path.display()
        ))
    })?;
    if metadata.len() > crate::MAX_PNG_INPUT_BYTES as u64 {
        return Err(AppError::invalid_input(
            "--diff-against image exceeds the 64 MiB input budget",
        ));
    }
    let prev_bytes = std::fs::read(prev_path).map_err(|error| {
        AppError::invalid_input(format!(
            "Failed to read --diff-against image '{}': {error}",
            prev_path.display()
        ))
    })?;
    let diff = adapter.diff_images(&prev_bytes, after_bytes, deadline)?;
    let mut obj = json!({
        "changed": diff.changed,
        "changed_cells": diff.changed_cells,
        "total_cells": diff.total_cells,
    });
    if let Some(rect) = diff.changed_rect {
        obj["changed_rect"] = json!({
            "x": rect.x,
            "y": rect.y,
            "width": rect.width,
            "height": rect.height,
        });
    }
    Ok(obj)
}

fn resolve_target(
    args: &ScreenshotArgs,
    adapter: &dyn PlatformAdapter,
    deadline: crate::Deadline,
) -> Result<ScreenshotTarget, AppError> {
    if args.screen.is_some() && (args.app.is_some() || args.window_id.is_some()) {
        return Err(AppError::invalid_input_with_suggestion(
            "--screen cannot be combined with --app or --window-id",
            "Choose exactly one display target or one app/window target.",
        ));
    }
    if let Some(screen) = args.screen {
        let displays = adapter.list_displays(deadline).map_err(AppError::from)?;
        if screen >= displays.len() {
            return Err(AppError::Adapter(
                AdapterError::new(
                    ErrorCode::InvalidArgs,
                    format!(
                        "Display index {screen} out of range; {} display(s) available",
                        displays.len()
                    ),
                )
                .with_suggestion(
                    "Run 'list-displays' to see the display indexes this session has, then use one of them",
                )
                .with_details(json!({
                    "display_count": displays.len(),
                    "display_ids": displays.iter().map(|display| display.id.clone()).collect::<Vec<_>>()
                }))
                .with_disposition(crate::DeliverySemantics::not_delivered()),
            ));
        }
        return Ok(ScreenshotTarget::Display {
            index: screen,
            expected: displays[screen].clone(),
        });
    }

    if let Some(window_id) = &args.window_id {
        let expected_app = args
            .app
            .as_deref()
            .map(|name| crate::commands::helpers::resolve_app(Some(name), adapter, deadline))
            .transpose()?;
        let filter = WindowFilter {
            focused_only: false,
            app: args.app.clone(),
        };
        let mut candidates = adapter
            .list_windows(&filter, deadline)?
            .into_iter()
            .filter(|window| &window.id == window_id)
            .collect::<Vec<_>>();
        if candidates
            .iter()
            .any(|window| window.process_instance.as_deref().is_none_or(str::is_empty))
        {
            return Err(AppError::Adapter(
                AdapterError::new(
                    ErrorCode::ActionNotSupported,
                    "Matching window has incomplete process identity",
                )
                .with_suggestion("Refresh the target with 'list-windows', then retry")
                .with_disposition(crate::DeliverySemantics::not_delivered()),
            ));
        }
        if let Some(app) = expected_app.as_ref() {
            let instance = crate::commands::helpers::process_identity(app)?.instance;
            candidates.retain(|window| {
                window.pid == app.pid
                    && window.process_instance.as_deref() == Some(instance.as_str())
            });
        }
        let win = select_unique_window(
            candidates,
            window_id,
            expected_app.as_ref(),
            adapter,
            deadline,
        )?;
        return Ok(ScreenshotTarget::ExactWindow(win));
    }

    if let Some(app_name) = &args.app {
        let app = crate::commands::helpers::resolve_app(Some(app_name), adapter, deadline)?;
        let win = crate::system::window_lookup::find_window_for_process(
            crate::commands::helpers::process_identity(&app)?,
            adapter,
            deadline,
        )?;
        return Ok(ScreenshotTarget::ExactWindow(win));
    }

    Ok(ScreenshotTarget::FullScreen)
}

fn missing_window_error(
    window_id: &str,
    expected_app: Option<&crate::AppInfo>,
    adapter: &dyn PlatformAdapter,
    deadline: Deadline,
) -> AppError {
    let stopped = expected_app.filter(|app| {
        let Ok(process) = crate::commands::helpers::process_identity(app) else {
            return false;
        };
        let probe = deadline.capped(PROCESS_STATE_PROBE_BUDGET);
        adapter.process_state(process, probe).ok() == Some(ProcessState::Unresponsive)
    });
    if let Some(app) = stopped {
        return AdapterError::app_unresponsive(&app.name).into();
    }
    AdapterError::new(
        ErrorCode::WindowNotFound,
        format!("Window '{window_id}' was not found"),
    )
    .with_suggestion("Run 'list-windows' to refresh window IDs, then retry.")
    .unsent()
    .into()
}

fn select_unique_window(
    mut candidates: Vec<crate::WindowInfo>,
    window_id: &str,
    expected_app: Option<&crate::AppInfo>,
    adapter: &dyn PlatformAdapter,
    deadline: Deadline,
) -> Result<crate::WindowInfo, AppError> {
    match candidates.len() {
        0 => Err(missing_window_error(
            window_id,
            expected_app,
            adapter,
            deadline,
        )),
        1 => Ok(candidates.swap_remove(0)),
        _ => Err(AdapterError::ambiguous_target(format!(
            "Multiple windows matched id '{window_id}'"
        ))
        .with_details(json!({ "candidate_count": candidates.len() }))
        .into()),
    }
}

#[cfg(test)]
#[path = "screenshot_deadline_tests.rs"]
mod deadline_tests;
