use super::*;
use crate::{ElementIdentifier, IdentifierKind, NodeIdentity, NodePresentation};
use serde_json::json;

fn make_node(
    role: &str,
    name: Option<&str>,
    automation_id: Option<&str>,
    states: &[&str],
    bounds: Option<Rect>,
    children: Vec<AccessibilityNode>,
) -> AccessibilityNode {
    AccessibilityNode {
        ref_id: None,
        role: role.to_string(),
        identity: NodeIdentity {
            retained_object: None,
            name: name.map(ToOwned::to_owned),
            value: None,
            description: None,
            native_id: automation_id.map(|id| ElementIdentifier {
                kind: IdentifierKind::AutomationId,
                value: id.to_string(),
            }),
        },
        presentation: NodePresentation {
            hint: None,
            states: states.iter().map(|s| (*s).to_string()).collect(),
            available_actions: Vec::new(),
            bounds,
            ref_bounds: None,
            descriptors: Default::default(),
        },
        children_count: None,
        subtree_truncated: false,
        children,
    }
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn sample_window() -> AccessibilityNode {
    make_node(
        "window",
        Some("Workspace"),
        Some("MainWindow"),
        &[],
        Some(rect(0.0, 0.0, 1280.0, 800.0)),
        vec![
            make_node(
                "textfield",
                Some("Search"),
                Some("searchInput"),
                &[],
                Some(rect(16.0, 16.0, 320.0, 32.0)),
                vec![],
            ),
            make_node(
                "button",
                Some("Send"),
                Some("btnSend"),
                &[],
                Some(rect(350.0, 16.0, 80.0, 32.0)),
                vec![],
            ),
            make_node(
                "button",
                Some("Cancel"),
                Some("btnCancel"),
                &[],
                Some(rect(440.0, 16.0, 80.0, 32.0)),
                vec![],
            ),
        ],
    )
}

#[test]
fn identical_trees_produce_perfect_stability_and_zero_diffs() {
    let before = sample_window();
    let after = sample_window();

    let report = diff_trees(&before, &after);
    assert_eq!(report.summary.before_node_count, 4);
    assert_eq!(report.summary.after_node_count, 4);
    assert_eq!(report.summary.matched_count, 4);
    assert_eq!(report.summary.unchanged_count, 4);
    assert_eq!(report.summary.drifted_count, 0);
    assert_eq!(report.summary.added_count, 0);
    assert_eq!(report.summary.removed_count, 0);
    assert_eq!(report.summary.breaking_change_count, 0);
    assert_eq!(report.summary.stability_score, 1.0);
    assert_eq!(report.summary.grade, StabilityGrade::Stable);
    assert!(report.added.is_empty());
    assert!(report.removed.is_empty());
    assert!(report.drifted.is_empty());
}

#[test]
fn detects_added_and_removed_nodes_without_cascading_false_diffs() {
    let before = sample_window();
    let mut after = sample_window();
    // Insert a banner at index 0 (shifting all existing children by +1) and remove Cancel.
    after.children.pop(); // remove btnCancel
    after.children.insert(
        0,
        make_node(
            "group",
            Some("AnnouncementBanner"),
            Some("bannerTop"),
            &[],
            Some(rect(0.0, 0.0, 1280.0, 40.0)),
            vec![],
        ),
    );

    let report = diff_trees(&before, &after);
    assert_eq!(report.summary.added_count, 1);
    assert_eq!(report.added[0].automation_id.as_deref(), Some("bannerTop"));
    assert_eq!(report.summary.removed_count, 1);
    assert_eq!(
        report.removed[0].automation_id.as_deref(),
        Some("btnCancel")
    );
    // Search & Send stayed matched by AutomationId and only recorded PathMoved, not removed+added.
    assert_eq!(report.summary.matched_count, 3);
    assert_eq!(report.summary.drifted_count, 2);
    for drifted in &report.drifted {
        assert_eq!(drifted.match_strategy, MatchStrategy::AutomationId);
        assert!(
            drifted
                .drifts
                .iter()
                .any(|d| matches!(d, AttributeDrift::PathMoved { .. }))
        );
        assert!(!drifted.breaking);
    }
}

#[test]
fn detects_name_control_type_enabled_and_bounds_drift_on_automation_id_anchor() {
    let before = sample_window();
    let mut after = sample_window();
    // Mutate btnSend in place: rename, change ControlType, disable, and shift bounds.
    let btn = &mut after.children[1];
    btn.identity.name = Some("Submit Message".into());
    btn.role = "menuitem".into();
    btn.presentation.states = vec![state::DISABLED.into()];
    btn.presentation.bounds = Some(rect(380.0, 56.0, 110.0, 36.0));

    let report = diff_trees(&before, &after);
    assert_eq!(report.summary.drifted_count, 1);
    assert_eq!(report.summary.breaking_change_count, 1);
    let node = &report.drifted[0];
    assert_eq!(node.match_strategy, MatchStrategy::AutomationId);
    assert!(node.breaking);
    assert!(node.drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::NameChanged { before: Some(b), after: Some(a) }
            if b == "Send" && a == "Submit Message"
    )));
    assert!(node.drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::ControlTypeChanged { before, after }
            if before == "button" && after == "menuitem"
    )));
    assert!(node.drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::EnabledChanged {
            before: true,
            after: false
        }
    )));
    assert!(node.drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::BoundsShifted(delta)
            if delta.dx == 30.0 && delta.dy == 40.0 && delta.dw == 30.0 && delta.dh == 4.0 && delta.displacement_px == 50.0
    )));
}

#[test]
fn detects_automation_id_drift_when_control_keeps_path_and_role() {
    let before = make_node(
        "window",
        Some("Editor"),
        None,
        &[],
        None,
        vec![make_node(
            "button",
            Some("Save"),
            Some("btn_save_v1"),
            &[],
            Some(rect(10.0, 10.0, 60.0, 24.0)),
            vec![],
        )],
    );
    let after = make_node(
        "window",
        Some("Editor"),
        None,
        &[],
        None,
        vec![make_node(
            "button",
            Some("Save"),
            Some("btn_save_v2"),
            &[],
            Some(rect(10.0, 10.0, 60.0, 24.0)),
            vec![],
        )],
    );

    // Same path + same (role, name) pairs via ExactPathAndIdentity and surfaces AutomationIdChanged!
    let report = diff_trees(&before, &after);
    assert_eq!(report.summary.drifted_count, 1);
    assert_eq!(report.summary.breaking_change_count, 1);
    assert!(report.drifted[0].drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::AutomationIdChanged { before: Some(b), after: Some(a) }
            if b == "btn_save_v1" && a == "btn_save_v2"
    )));
}

#[test]
fn respects_bounds_tolerance_and_ignore_focus_state_options() {
    let before = make_node(
        "window",
        Some("App"),
        Some("win"),
        &[],
        Some(rect(0.0, 0.0, 800.0, 600.0)),
        vec![make_node(
            "textfield",
            Some("Title"),
            Some("titleInput"),
            &[state::FOCUSED],
            Some(rect(20.0, 30.0, 200.0, 28.0)),
            vec![],
        )],
    );
    let after = make_node(
        "window",
        Some("App"),
        Some("win"),
        &[],
        Some(rect(0.0, 0.0, 800.0, 600.0)),
        vec![make_node(
            "textfield",
            Some("Title"),
            Some("titleInput"),
            &[],
            Some(rect(20.5, 30.8, 200.0, 28.0)),
            vec![],
        )],
    );

    // Default tolerance (1.0 px) ignores 0.8 px jitter, but focus change is tracked by default.
    let default_report = diff_trees(&before, &after);
    assert_eq!(default_report.summary.drifted_count, 1);
    assert!(default_report.drifted[0].drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::StateChanged { added, removed }
            if added.is_empty() && removed == &vec!["focused".to_string()]
    )));
    assert!(
        !default_report.drifted[0]
            .drifts
            .iter()
            .any(|d| matches!(d, AttributeDrift::BoundsShifted(_)))
    );

    // With ignore_focus_state=true, the trees are completely stable.
    let quiet = diff_trees_with_options(
        &before,
        &after,
        &TreeDiffOptions {
            bounds_tolerance_px: 1.0,
            ignore_focus_state: true,
            ..Default::default()
        },
    );
    assert_eq!(quiet.summary.drifted_count, 0);
    assert_eq!(quiet.summary.stability_score, 1.0);
    assert_eq!(quiet.summary.grade, StabilityGrade::Stable);

    // With tighter tolerance (0.25 px), the 0.8 px shift is reported.
    let strict = diff_trees_with_options(
        &before,
        &after,
        &TreeDiffOptions {
            bounds_tolerance_px: 0.25,
            ignore_focus_state: true,
            ..Default::default()
        },
    );
    assert_eq!(strict.summary.drifted_count, 1);
    assert!(
        strict.drifted[0]
            .drifts
            .iter()
            .any(|d| matches!(d, AttributeDrift::BoundsShifted(_)))
    );
}

#[test]
fn pairs_anonymous_reordered_siblings_by_geometry_and_tracks_value_changes() {
    let mut before_input = make_node(
        "textfield",
        None,
        None,
        &[],
        Some(rect(100.0, 200.0, 240.0, 30.0)),
        vec![],
    );
    before_input.identity.value = Some("draft-1".into());
    let before = make_node("window", Some("Chat"), None, &[], None, vec![before_input]);

    let mut after_input = make_node(
        "textfield",
        None,
        None,
        &[],
        Some(rect(112.0, 204.0, 240.0, 30.0)),
        vec![],
    );
    after_input.identity.value = Some("draft-2".into());
    let after = make_node(
        "window",
        Some("Chat"),
        None,
        &[],
        None,
        vec![
            make_node(
                "static_text",
                Some("Header"),
                None,
                &[],
                Some(rect(0.0, 0.0, 200.0, 20.0)),
                vec![],
            ),
            after_input,
        ],
    );

    let report = diff_trees(&before, &after);
    assert_eq!(report.summary.added_count, 1);
    assert_eq!(report.summary.removed_count, 0);
    assert_eq!(report.summary.drifted_count, 1);
    assert_eq!(
        report.drifted[0].match_strategy,
        MatchStrategy::SiblingGeometry
    );
    assert!(report.drifted[0].drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::ValueChanged { before: Some(b), after: Some(a) }
            if b == "draft-1" && a == "draft-2"
    )));
}

#[test]
fn parses_both_snapshot_envelopes_and_raw_tree_json_deterministically() {
    let before_envelope = json!({
        "app": "DemoApp",
        "snapshot_id": "s1",
        "tree": {
            "role": "window",
            "name": "Demo",
            "children": [
                { "role": "button", "name": "OK", "bounds": { "x": 10.0, "y": 10.0, "width": 80.0, "height": 28.0 } }
            ]
        }
    });
    let after_raw = json!({
        "role": "window",
        "name": "Demo",
        "children": [
            { "role": "button", "name": "Confirm", "bounds": { "x": 10.0, "y": 10.0, "width": 80.0, "height": 28.0 } }
        ]
    });

    let r1 = diff_snapshot_json(&before_envelope, &after_raw, &TreeDiffOptions::default()).unwrap();
    let r2 = diff_snapshot_json(&before_envelope, &after_raw, &TreeDiffOptions::default()).unwrap();
    assert_eq!(
        serde_json::to_string(&r1).unwrap(),
        serde_json::to_string(&r2).unwrap(),
        "diff output must be byte-deterministic"
    );
    assert_eq!(r1.summary.drifted_count, 1);
    assert!(r1.drifted[0].drifts.iter().any(|d| matches!(
        d,
        AttributeDrift::NameChanged { before: Some(b), after: Some(a) }
            if b == "OK" && a == "Confirm"
    )));

    let err = diff_snapshot_json(
        &json!("not-an-object"),
        &after_raw,
        &TreeDiffOptions::default(),
    )
    .unwrap_err();
    assert_eq!(err.code(), "INVALID_ARGS");
}

#[test]
fn complete_ui_rewrite_produces_breaking_change_grade_and_low_stability() {
    let before = sample_window();
    let after = make_node(
        "window",
        Some("RedesignedApp"),
        Some("NewRoot"),
        &[],
        Some(rect(0.0, 0.0, 1920.0, 1080.0)),
        vec![
            make_node("tab", Some("Overview"), Some("tab1"), &[], None, vec![]),
            make_node("tab", Some("Settings"), Some("tab2"), &[], None, vec![]),
            make_node("list", Some("Feed"), Some("feedList"), &[], None, vec![]),
            make_node("menu", Some("Actions"), Some("actMenu"), &[], None, vec![]),
        ],
    );

    let report = diff_trees(&before, &after);
    assert_eq!(report.summary.grade, StabilityGrade::BreakingChange);
    assert!(report.summary.stability_score < 0.5);
    assert_eq!(report.summary.added_count, 4);
    assert_eq!(report.summary.removed_count, 3);
}

#[test]
fn state_ordering_differences_do_not_trigger_false_drifts() {
    let before = make_node(
        "checkbox",
        Some("Remember me"),
        Some("chkRemember"),
        &[state::CHECKED, state::FOCUSED],
        None,
        vec![],
    );
    let after = make_node(
        "checkbox",
        Some("Remember me"),
        Some("chkRemember"),
        &[state::FOCUSED, state::CHECKED],
        None,
        vec![],
    );

    let report = diff_trees(&before, &after);
    assert_eq!(report.summary.drifted_count, 0);
    assert_eq!(report.summary.stability_score, 1.0);
}
