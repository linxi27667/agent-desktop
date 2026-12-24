//! Screenshot orchestration: target dispatch, identity sandwich, precedence.

use agent_desktop_core::{
    AdapterError, Deadline, DeliverySemantics, DisplayInfo, ErrorCode, ImageBuffer, ImageFormat,
    ScreenshotAnnotation, ScreenshotOptions, ScreenshotTarget, WindowInfo,
};

use super::annotate::{collect_annotations, draw_annotations};

use super::capture_backend::{
    CaptureSubject, capture_with_precedence, capture_with_precedence_raw,
};
use super::image_ops::{RawBgraFrame, black_out_rects, downscale_bgra_max_edge};
use super::jpeg_codec::encode_bgra_to_jpeg;
use super::password_mask::collect_password_rects;
use super::png_codec::encode_bgra_to_png;
use crate::system::display::{
    capture_selection, display_at, scale_for_bounds, verify_display_identity,
};
use crate::system::window::window_ops::parse_handle;
use crate::system::window::window_resolve::resolve_window_strict;

pub(crate) fn screenshot(
    target: ScreenshotTarget,
    deadline: Deadline,
) -> Result<ImageBuffer, AdapterError> {
    dispatch_target(target, deadline).map_err(not_delivered)
}

pub(crate) fn screenshot_with_options(
    target: ScreenshotTarget,
    options: ScreenshotOptions,
    deadline: Deadline,
) -> Result<ImageBuffer, AdapterError> {
    screenshot_annotated(target, options, deadline).map(|(buf, _)| buf)
}

pub(crate) fn screenshot_annotated(
    target: ScreenshotTarget,
    options: ScreenshotOptions,
    deadline: Deadline,
) -> Result<(ImageBuffer, Vec<ScreenshotAnnotation>), AdapterError> {
    dispatch_target_with_options(target, options, deadline).map_err(not_delivered)
}

fn dispatch_target_with_options(
    target: ScreenshotTarget,
    options: ScreenshotOptions,
    deadline: Deadline,
) -> Result<(ImageBuffer, Vec<ScreenshotAnnotation>), AdapterError> {
    deadline.ensure_remaining()?;
    match target {
        ScreenshotTarget::Screen(index) => {
            let expected = display_at(index, deadline)?;
            capture_display_with_options(index, &expected, options, deadline)
        }
        ScreenshotTarget::Display { index, expected } => {
            capture_display_with_options(index, &expected, options, deadline)
        }
        ScreenshotTarget::ExactWindow(window) => {
            capture_window_with_options(&window, options, deadline)
        }
        ScreenshotTarget::FullScreen => {
            let expected = display_at(0, deadline)?;
            capture_display_with_options(0, &expected, options, deadline)
        }
    }
}

fn capture_display_with_options(
    index: usize,
    expected: &DisplayInfo,
    options: ScreenshotOptions,
    deadline: Deadline,
) -> Result<(ImageBuffer, Vec<ScreenshotAnnotation>), AdapterError> {
    deadline.ensure_remaining()?;
    let (raw_index, current) = capture_selection(expected, deadline)?;
    deadline.ensure_remaining()?;
    verify_display_identity(index, expected, &current)?;
    let subject = CaptureSubject::Display { index: raw_index };
    let frame = capture_with_precedence_raw(subject, deadline)?;
    let image = finalize_frame(frame, subject, options, deadline)?;
    deadline.ensure_remaining()?;
    if !skip_post_identity() {
        let after = display_at(raw_index, deadline)?;
        deadline.ensure_remaining()?;
        verify_display_identity(index, &current, &after)?;
    }
    Ok(image)
}

fn capture_window_with_options(
    window: &WindowInfo,
    options: ScreenshotOptions,
    deadline: Deadline,
) -> Result<(ImageBuffer, Vec<ScreenshotAnnotation>), AdapterError> {
    if window.process_instance.is_none() {
        return Err(AdapterError::new(
            ErrorCode::InvalidArgs,
            "Exact window screenshot requires a process instance token",
        )
        .with_suggestion("Refresh the target with 'list-windows', then retry")
        .with_disposition(DeliverySemantics::not_delivered()));
    }
    deadline.ensure_remaining()?;
    let verified = resolve_window_strict(window, deadline)?;
    let handle = parse_handle(&verified.id);
    if handle.is_null() {
        return Err(AdapterError::new(
            ErrorCode::InvalidArgs,
            "window id is not a Windows HWND-shaped id",
        )
        .with_disposition(DeliverySemantics::not_delivered()));
    }
    let scale = scale_for_bounds(verified.bounds, deadline)?;
    deadline.ensure_remaining()?;
    let subject = CaptureSubject::Window {
        handle,
        scale_factor: scale,
    };
    let frame = capture_with_precedence_raw(subject, deadline)?;
    let image = finalize_frame(frame, subject, options, deadline)?;
    deadline.ensure_remaining()?;
    if !skip_post_identity() {
        if force_post_identity_failure() {
            return Err(AdapterError::new(
                ErrorCode::StaleRef,
                "window identity could not be re-proved after capture",
            )
            .with_suggestion("Run 'list-windows' to refresh window identifiers, then retry.")
            .with_disposition(DeliverySemantics::not_delivered()));
        }
        resolve_window_strict(&verified, deadline)?;
    }
    Ok(image)
}

fn finalize_frame(
    mut frame: RawBgraFrame,
    subject: CaptureSubject,
    options: ScreenshotOptions,
    deadline: Deadline,
) -> Result<(ImageBuffer, Vec<ScreenshotAnnotation>), AdapterError> {
    let orig_size = (frame.width, frame.height);
    if options.mask_passwords {
        let rects = collect_password_rects(subject, frame.screen_origin, orig_size, deadline)?;
        if !rects.is_empty() {
            black_out_rects(&mut frame.pixels, frame.width, frame.height, &rects);
        }
    }
    let annotations = if options.annotate {
        collect_annotations(subject, frame.screen_origin, orig_size, deadline)
    } else {
        Vec::new()
    };
    if let Some(max_edge) = options.max_edge {
        frame = downscale_bgra_max_edge(frame, max_edge);
    }
    if !annotations.is_empty() && orig_size.0 > 0 && orig_size.1 > 0 {
        let scale = (
            f64::from(frame.width) / f64::from(orig_size.0),
            f64::from(frame.height) / f64::from(orig_size.1),
        );
        draw_annotations(&mut frame, &annotations, scale);
    }
    let stride = frame
        .width
        .checked_mul(4)
        .ok_or_else(|| AdapterError::internal("screenshot stride overflowed"))?;
    let data = match options.format {
        ImageFormat::Png => {
            encode_bgra_to_png(&frame.pixels, frame.width, frame.height, stride, deadline)?
        }
        ImageFormat::Jpg => {
            encode_bgra_to_jpeg(&frame.pixels, frame.width, frame.height, stride, deadline)?
        }
    };
    Ok((
        ImageBuffer {
            data,
            format: options.format,
            width: frame.width,
            height: frame.height,
            scale_factor: frame.scale_factor,
        },
        annotations,
    ))
}

fn dispatch_target(
    target: ScreenshotTarget,
    deadline: Deadline,
) -> Result<ImageBuffer, AdapterError> {
    deadline.ensure_remaining()?;
    match target {
        ScreenshotTarget::Screen(index) => capture_screen(index, deadline),
        ScreenshotTarget::Display { index, expected } => {
            capture_display(index, &expected, deadline)
        }
        ScreenshotTarget::ExactWindow(window) => capture_window(&window, deadline),
        ScreenshotTarget::FullScreen => capture_screen(0, deadline),
    }
}

fn not_delivered(error: AdapterError) -> AdapterError {
    if error.disposition == DeliverySemantics::Unknown {
        error.with_disposition(DeliverySemantics::not_delivered())
    } else {
        error
    }
}

pub(crate) fn capture_screen(
    index: usize,
    deadline: Deadline,
) -> Result<ImageBuffer, AdapterError> {
    deadline.ensure_remaining()?;
    let expected = display_at(index, deadline)?;
    capture_display(index, &expected, deadline)
}

pub(crate) fn capture_display(
    index: usize,
    expected: &DisplayInfo,
    deadline: Deadline,
) -> Result<ImageBuffer, AdapterError> {
    deadline.ensure_remaining()?;
    let (raw_index, current) = capture_selection(expected, deadline)?;
    deadline.ensure_remaining()?;
    verify_display_identity(index, expected, &current)?;
    let captured = capture_with_precedence(CaptureSubject::Display { index: raw_index }, deadline)?;
    deadline.ensure_remaining()?;
    if !skip_post_identity() {
        let after = display_at(raw_index, deadline)?;
        deadline.ensure_remaining()?;
        verify_display_identity(index, &current, &after)?;
    }
    Ok(captured)
}

pub(crate) fn capture_window(
    window: &WindowInfo,
    deadline: Deadline,
) -> Result<ImageBuffer, AdapterError> {
    if window.process_instance.is_none() {
        return Err(AdapterError::new(
            ErrorCode::InvalidArgs,
            "Exact window screenshot requires a process instance token",
        )
        .with_suggestion("Refresh the target with 'list-windows', then retry")
        .with_disposition(DeliverySemantics::not_delivered()));
    }
    deadline.ensure_remaining()?;
    let verified = resolve_window_strict(window, deadline)?;
    let handle = parse_handle(&verified.id);
    if handle.is_null() {
        return Err(AdapterError::new(
            ErrorCode::InvalidArgs,
            "window id is not a Windows HWND-shaped id",
        )
        .with_disposition(DeliverySemantics::not_delivered()));
    }
    let scale = scale_for_bounds(verified.bounds, deadline)?;
    deadline.ensure_remaining()?;
    let captured = capture_with_precedence(
        CaptureSubject::Window {
            handle,
            scale_factor: scale,
        },
        deadline,
    )?;
    deadline.ensure_remaining()?;
    if !skip_post_identity() {
        if force_post_identity_failure() {
            return Err(AdapterError::new(
                ErrorCode::StaleRef,
                "window identity could not be re-proved after capture",
            )
            .with_suggestion("Run 'list-windows' to refresh window identifiers, then retry.")
            .with_disposition(DeliverySemantics::not_delivered()));
        }
        resolve_window_strict(&verified, deadline)?;
    }
    Ok(captured)
}

#[cfg(test)]
fn skip_post_identity() -> bool {
    test_hooks::skip_post_identity()
}

#[cfg(not(test))]
fn skip_post_identity() -> bool {
    false
}

#[cfg(test)]
fn force_post_identity_failure() -> bool {
    test_hooks::force_post_identity_failure()
}

#[cfg(not(test))]
fn force_post_identity_failure() -> bool {
    false
}

#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::Cell;

    thread_local! {
        static SKIP_POST_IDENTITY: Cell<bool> = const { Cell::new(false) };
        static FORCE_POST_IDENTITY_FAILURE: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn skip_post_identity() -> bool {
        SKIP_POST_IDENTITY.with(Cell::get)
    }

    pub(crate) fn force_post_identity_failure() -> bool {
        FORCE_POST_IDENTITY_FAILURE.with(Cell::get)
    }

    pub(crate) fn with_skip_post_identity<R>(run: impl FnOnce() -> R) -> R {
        crate::system::fixture::test_support::with_flag(&SKIP_POST_IDENTITY, true, run)
    }

    pub(crate) fn with_force_post_identity_failure<R>(run: impl FnOnce() -> R) -> R {
        crate::system::fixture::test_support::with_flag(&FORCE_POST_IDENTITY_FAILURE, true, run)
    }
}

#[cfg(test)]
pub(crate) fn coerce_screenshot_disposition_for_test(error: AdapterError) -> AdapterError {
    not_delivered(error)
}

#[cfg(all(test, target_os = "windows"))]
#[path = "screenshot_tests.rs"]
mod tests;
