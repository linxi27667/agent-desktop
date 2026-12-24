use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use agent_desktop_core::{CommandContext, InteractionLease, PermissionReport};
use serde_json::json;

use super::*;

struct PreemptingAdapter {
    clears: AtomicUsize,
    guard_starts: AtomicUsize,
    trigger_after_clears: usize,
    triggered: Arc<AtomicBool>,
}

struct FlagPreemptionGuard {
    triggered: Arc<AtomicBool>,
}

impl agent_desktop_core::PreemptionGuard for FlagPreemptionGuard {
    fn triggered(&self) -> Option<agent_desktop_core::PreemptionEvent> {
        self.triggered
            .load(Ordering::SeqCst)
            .then(|| agent_desktop_core::PreemptionEvent {
                kind: "user_pointer_moved",
                detail: "pointer moved (15, 0) px beyond 10 px".into(),
            })
    }
}

impl agent_desktop_core::ObservationOps for PreemptingAdapter {}
impl agent_desktop_core::ActionOps for PreemptingAdapter {}

impl agent_desktop_core::InputOps for PreemptingAdapter {
    fn start_preemption_guard(
        &self,
        _pointer_threshold_px: u32,
    ) -> Result<Option<Box<dyn agent_desktop_core::PreemptionGuard>>, AdapterError> {
        self.guard_starts.fetch_add(1, Ordering::SeqCst);
        Ok(Some(Box::new(FlagPreemptionGuard {
            triggered: Arc::clone(&self.triggered),
        })))
    }

    fn clear_clipboard(
        &self,
        _lease: &InteractionLease,
    ) -> Result<agent_desktop_core::OperationReport, AdapterError> {
        let count = self.clears.fetch_add(1, Ordering::SeqCst) + 1;
        if count >= self.trigger_after_clears {
            self.triggered.store(true, Ordering::SeqCst);
        }
        Ok(agent_desktop_core::OperationReport::delivered_unverified(
            "test",
            agent_desktop_core::OperationTarget::Clipboard,
        ))
    }
}

impl agent_desktop_core::SystemOps for PreemptingAdapter {
    fn acquire_interaction_lease(
        &self,
        deadline: agent_desktop_core::Deadline,
    ) -> Result<agent_desktop_core::InteractionLease, AdapterError> {
        agent_desktop_core::InteractionLease::guarded(deadline, ())
    }
}

#[test]
fn abort_on_user_input_stops_remaining_entries_without_running_them() {
    let adapter = PreemptingAdapter {
        clears: AtomicUsize::new(0),
        guard_starts: AtomicUsize::new(0),
        trigger_after_clears: 1,
        triggered: Arc::new(AtomicBool::new(false)),
    };
    let output = execute(
        BatchArgs {
            commands_json: Some(
                json!([
                    {"command": "clipboard-clear", "args": {}},
                    {"command": "clipboard-clear", "args": {}}
                ])
                .to_string(),
            ),
            stdin: false,
            stop_on_error: false,
            timeout_ms: 60_000,
            abort_on_user_input: true,
            preempt_threshold_px: 10,
        },
        &adapter,
        &PermissionReport::default(),
        &CommandContext::default(),
    )
    .expect("preemption returns structured stopped batch output");

    assert_eq!(adapter.guard_starts.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.clears.load(Ordering::SeqCst), 1);
    assert_eq!(output["completed_entries"], 1);
    assert_eq!(output["not_started_entries"], 1);
    assert_eq!(output["stopped"]["reason"], "user_preempted");
    assert_eq!(output["stopped"]["trigger"], "user_pointer_moved");
    assert_eq!(output["results"][1]["not_started_reason"], "user_preempted");
}

#[test]
fn disabled_abort_on_user_input_does_not_start_preemption_guard() {
    let adapter = PreemptingAdapter {
        clears: AtomicUsize::new(0),
        guard_starts: AtomicUsize::new(0),
        trigger_after_clears: 1,
        triggered: Arc::new(AtomicBool::new(false)),
    };
    let output = execute(
        BatchArgs {
            commands_json: Some(
                json!([
                    {"command": "clipboard-clear", "args": {}},
                    {"command": "clipboard-clear", "args": {}}
                ])
                .to_string(),
            ),
            stdin: false,
            stop_on_error: false,
            timeout_ms: 60_000,
            abort_on_user_input: false,
            preempt_threshold_px: 10,
        },
        &adapter,
        &PermissionReport::default(),
        &CommandContext::default(),
    )
    .expect("batch succeeds when preemption guard is disabled");

    assert_eq!(adapter.guard_starts.load(Ordering::SeqCst), 0);
    assert_eq!(adapter.clears.load(Ordering::SeqCst), 2);
    assert_eq!(output["completed_entries"], 2);
}
