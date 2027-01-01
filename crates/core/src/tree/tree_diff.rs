//! Deterministic structural diffing for UI Automation / accessibility snapshots.
//!
//! Compares two [`AccessibilityNode`] trees offline without touching any live
//! desktop surface, emitting exact added, removed, and attribute-drifted nodes
//! (`Name`, `ControlType`/role, `AutomationId`, `Enabled`, `Bounds`, states,
//! value, and structural path moves) alongside a bounded `[0.0, 1.0]`
//! stability score for regression detection.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AccessibilityNode, AppError, Rect, tree::state};

/// Configuration knobs for [`diff_trees_with_options`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeDiffOptions {
    /// Maximum per-axis pixel delta (`|dx|`, `|dy|`, `|dw|`, `|dh|`) tolerated
    /// without reporting a `BoundsShifted` drift. Defaults to `1.0` px to
    /// suppress sub-pixel DPI rounding noise.
    pub bounds_tolerance_px: f64,
    /// Maximum center-to-center Euclidean distance (in logical pixels) allowed
    /// when heuristically pairing reordered anonymous siblings by geometry.
    pub max_match_distance_px: f64,
    /// Ignore transient `"focused"` state transitions when computing drifts.
    pub ignore_focus_state: bool,
    /// Include `value` field changes in `drifts`.
    pub track_value_changes: bool,
}

impl Default for TreeDiffOptions {
    fn default() -> Self {
        Self {
            bounds_tolerance_px: 1.0,
            max_match_distance_px: 200.0,
            ignore_focus_state: false,
            track_value_changes: true,
        }
    }
}

/// Compact, deterministic summary of a single UIA / accessibility tree node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeNodeSummary {
    pub path: String,
    pub depth: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ref_id: Option<String>,
    pub control_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub states: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Rect>,
}

/// Geometric shift between two matched nodes' bounding rectangles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoundsDelta {
    pub dx: f64,
    pub dy: f64,
    pub dw: f64,
    pub dh: f64,
    pub displacement_px: f64,
    pub max_axis_delta_px: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Rect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Rect>,
}

/// Classification of an individual attribute drift on a matched node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttributeDrift {
    NameChanged {
        before: Option<String>,
        after: Option<String>,
    },
    ControlTypeChanged {
        before: String,
        after: String,
    },
    AutomationIdChanged {
        before: Option<String>,
        after: Option<String>,
    },
    EnabledChanged {
        before: bool,
        after: bool,
    },
    BoundsShifted(BoundsDelta),
    StateChanged {
        #[serde(skip_serializing_if = "Vec::is_empty", default)]
        added: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty", default)]
        removed: Vec<String>,
    },
    ValueChanged {
        before: Option<String>,
        after: Option<String>,
    },
    PathMoved {
        before_path: String,
        after_path: String,
    },
}

/// Strategy used to pair a node from `before` with a node from `after`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchStrategy {
    AutomationId,
    ExactPathAndIdentity,
    ExactPath,
    SiblingIdentity,
    SiblingGeometry,
}

/// A matched node whose attributes or position drifted between snapshots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriftedNode {
    pub before_path: String,
    pub after_path: String,
    pub match_strategy: MatchStrategy,
    pub before: TreeNodeSummary,
    pub after: TreeNodeSummary,
    pub drifts: Vec<AttributeDrift>,
    pub severity_penalty: f64,
    pub breaking: bool,
}

/// High-level stability verdict derived from [`TreeDiffSummary::stability_score`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StabilityGrade {
    Stable,
    MinorDrift,
    ModerateDrift,
    BreakingChange,
}

/// Aggregate counters and stability score for a tree diff.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeDiffSummary {
    pub before_node_count: usize,
    pub after_node_count: usize,
    pub matched_count: usize,
    pub unchanged_count: usize,
    pub drifted_count: usize,
    pub added_count: usize,
    pub removed_count: usize,
    pub breaking_change_count: usize,
    pub stability_score: f64,
    pub grade: StabilityGrade,
}

/// Full deterministic diff report comparing two UIA / accessibility trees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeDiffReport {
    pub summary: TreeDiffSummary,
    pub added: Vec<TreeNodeSummary>,
    pub removed: Vec<TreeNodeSummary>,
    pub drifted: Vec<DriftedNode>,
}

#[derive(Debug, Clone)]
struct FlatNode {
    index: usize,
    parent_index: Option<usize>,
    path: String,
    depth: usize,
    ref_id: Option<String>,
    control_type: String,
    name: Option<String>,
    automation_id: Option<String>,
    value: Option<String>,
    enabled: bool,
    states: Vec<String>,
    bounds: Option<Rect>,
}

impl FlatNode {
    fn to_summary(&self) -> TreeNodeSummary {
        TreeNodeSummary {
            path: self.path.clone(),
            depth: self.depth,
            ref_id: self.ref_id.clone(),
            control_type: self.control_type.clone(),
            name: self.name.clone(),
            automation_id: self.automation_id.clone(),
            enabled: self.enabled,
            states: self.states.clone(),
            bounds: self.bounds,
        }
    }
}

/// Computes a deterministic structural diff using [`TreeDiffOptions::default`].
pub fn diff_trees(before: &AccessibilityNode, after: &AccessibilityNode) -> TreeDiffReport {
    diff_trees_with_options(before, after, &TreeDiffOptions::default())
}

/// Computes a deterministic structural diff between `before` and `after` using
/// custom [`TreeDiffOptions`].
pub fn diff_trees_with_options(
    before: &AccessibilityNode,
    after: &AccessibilityNode,
    options: &TreeDiffOptions,
) -> TreeDiffReport {
    let before_nodes = flatten_tree(before, options);
    let after_nodes = flatten_tree(after, options);

    let mut matched_before: Vec<Option<(usize, MatchStrategy)>> = vec![None; before_nodes.len()];
    let mut matched_after: Vec<bool> = vec![false; after_nodes.len()];

    // Pass 1: Match unique non-empty AutomationId anchors (local parent scope
    // first, then globally unique AutomationId across moves).
    match_by_automation_id(
        &before_nodes,
        &after_nodes,
        &mut matched_before,
        &mut matched_after,
    );

    // Pass 2: Match exact structural path + (control_type, name).
    match_by_exact_path(
        &before_nodes,
        &after_nodes,
        &mut matched_before,
        &mut matched_after,
        true,
    );

    // Pass 3: Match remaining nodes at identical structural path when either
    // control_type matches or non-empty name matches (captures in-place
    // Name / ControlType / AutomationId / Enabled / Bounds drift).
    match_by_exact_path(
        &before_nodes,
        &after_nodes,
        &mut matched_before,
        &mut matched_after,
        false,
    );

    // Pass 4: Match remaining siblings under paired parents by (control_type, name)
    // and then by geometric proximity within `max_match_distance_px`.
    match_siblings(
        &before_nodes,
        &after_nodes,
        &mut matched_before,
        &mut matched_after,
        options.max_match_distance_px,
    );

    let mut drifted = Vec::new();
    let mut unchanged_count = 0usize;
    let mut matched_count = 0usize;
    let mut breaking_change_count = 0usize;
    let mut stability_credit = 0.0f64;

    for (b_idx, pair) in matched_before.iter().enumerate() {
        let Some((a_idx, strategy)) = *pair else {
            continue;
        };
        matched_count += 1;
        let b_node = &before_nodes[b_idx];
        let a_node = &after_nodes[a_idx];
        let drifts = compute_drifts(b_node, a_node, options);
        if drifts.is_empty() {
            unchanged_count += 1;
            stability_credit += 1.0;
        } else {
            let penalty = round4(compute_penalty(&drifts));
            let breaking = drifts.iter().any(is_breaking_drift);
            if breaking {
                breaking_change_count += 1;
            }
            stability_credit += (1.0 - penalty).clamp(0.0, 1.0);
            drifted.push(DriftedNode {
                before_path: b_node.path.clone(),
                after_path: a_node.path.clone(),
                match_strategy: strategy,
                before: b_node.to_summary(),
                after: a_node.to_summary(),
                drifts,
                severity_penalty: penalty,
                breaking,
            });
        }
    }

    let removed: Vec<TreeNodeSummary> = before_nodes
        .iter()
        .enumerate()
        .filter(|(idx, _)| matched_before[*idx].is_none())
        .map(|(_, node)| node.to_summary())
        .collect();

    let added: Vec<TreeNodeSummary> = after_nodes
        .iter()
        .enumerate()
        .filter(|(idx, _)| !matched_after[*idx])
        .map(|(_, node)| node.to_summary())
        .collect();

    let union_nodes = unchanged_count + drifted.len() + added.len() + removed.len();
    let raw_score = if union_nodes == 0 {
        1.0
    } else {
        (stability_credit / union_nodes as f64).clamp(0.0, 1.0)
    };
    let stability_score = round4(raw_score);
    let grade = classify_grade(
        stability_score,
        added.len(),
        removed.len(),
        breaking_change_count,
    );

    TreeDiffReport {
        summary: TreeDiffSummary {
            before_node_count: before_nodes.len(),
            after_node_count: after_nodes.len(),
            matched_count,
            unchanged_count,
            drifted_count: drifted.len(),
            added_count: added.len(),
            removed_count: removed.len(),
            breaking_change_count,
            stability_score,
            grade,
        },
        added,
        removed,
        drifted,
    }
}

/// Parses two JSON values (either full `snapshot` envelopes containing a
/// top-level `"tree"` field or bare [`AccessibilityNode`] objects) and runs
/// [`diff_trees_with_options`].
pub fn diff_snapshot_json(
    before_json: &Value,
    after_json: &Value,
    options: &TreeDiffOptions,
) -> Result<TreeDiffReport, AppError> {
    let before = extract_tree_node(before_json, "before")?;
    let after = extract_tree_node(after_json, "after")?;
    Ok(diff_trees_with_options(&before, &after, options))
}

fn extract_tree_node(value: &Value, label: &str) -> Result<AccessibilityNode, AppError> {
    let tree_val = match value.get("tree") {
        Some(inner) if inner.is_object() => inner,
        _ => value,
    };
    serde_json::from_value(tree_val.clone()).map_err(|err| {
        AppError::invalid_input(format!(
            "Failed to parse '{label}' UIA snapshot tree: {err}"
        ))
    })
}

fn flatten_tree(root: &AccessibilityNode, options: &TreeDiffOptions) -> Vec<FlatNode> {
    let mut out = Vec::new();
    flatten_recursive(root, None, "root".to_string(), 0, options, &mut out);
    out
}

fn flatten_recursive(
    node: &AccessibilityNode,
    parent_index: Option<usize>,
    path: String,
    depth: usize,
    options: &TreeDiffOptions,
    out: &mut Vec<FlatNode>,
) {
    let index = out.len();
    let enabled = !state::has_state(&node.presentation.states, state::DISABLED);
    let mut states: Vec<String> = node
        .presentation
        .states
        .iter()
        .filter(|s| !(options.ignore_focus_state && s.as_str() == state::FOCUSED))
        .cloned()
        .collect();
    states.sort();
    states.dedup();

    let automation_id = node
        .identity
        .native_id
        .as_ref()
        .map(|id| id.value.trim())
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned);

    out.push(FlatNode {
        index,
        parent_index,
        path: path.clone(),
        depth,
        ref_id: node.ref_id.clone(),
        control_type: node.role.clone(),
        name: node.identity.name.clone(),
        automation_id,
        value: node.identity.value.clone(),
        enabled,
        states,
        bounds: node.presentation.bounds,
    });

    for (child_pos, child) in node.children.iter().enumerate() {
        let child_path = format!("{path}/{child_pos}");
        flatten_recursive(child, Some(index), child_path, depth + 1, options, out);
    }
}

fn match_by_automation_id(
    before: &[FlatNode],
    after: &[FlatNode],
    matched_before: &mut [Option<(usize, MatchStrategy)>],
    matched_after: &mut [bool],
) {
    // Sub-pass 1a: Exact (path, automation_id) match first.
    let mut after_by_path_id: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    for node in after {
        if let Some(id) = node.automation_id.as_deref() {
            after_by_path_id
                .entry((node.path.as_str(), id))
                .or_default()
                .push(node.index);
        }
    }
    for node in before {
        let Some(id) = node.automation_id.as_deref() else {
            continue;
        };
        if let Some(candidates) = after_by_path_id.get(&(node.path.as_str(), id)) {
            if let Some(&a_idx) = candidates.iter().find(|&&idx| !matched_after[idx]) {
                matched_before[node.index] = Some((a_idx, MatchStrategy::AutomationId));
                matched_after[a_idx] = true;
            }
        }
    }

    // Sub-pass 1b: Globally unique unmatched automation_id (catches moved/reordered controls).
    let mut before_by_id: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for node in before {
        if matched_before[node.index].is_none() {
            if let Some(id) = node.automation_id.as_deref() {
                before_by_id.entry(id).or_default().push(node.index);
            }
        }
    }
    let mut after_by_id: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for node in after {
        if !matched_after[node.index] {
            if let Some(id) = node.automation_id.as_deref() {
                after_by_id.entry(id).or_default().push(node.index);
            }
        }
    }

    for (id, b_list) in before_by_id {
        if let Some(a_list) = after_by_id.get(id) {
            for (&b_idx, &a_idx) in b_list.iter().zip(a_list.iter()) {
                if matched_before[b_idx].is_none() && !matched_after[a_idx] {
                    matched_before[b_idx] = Some((a_idx, MatchStrategy::AutomationId));
                    matched_after[a_idx] = true;
                }
            }
        }
    }
}

fn match_by_exact_path(
    before: &[FlatNode],
    after: &[FlatNode],
    matched_before: &mut [Option<(usize, MatchStrategy)>],
    matched_after: &mut [bool],
    require_same_identity: bool,
) {
    let mut after_by_path: BTreeMap<&str, usize> = BTreeMap::new();
    for node in after {
        if !matched_after[node.index] {
            after_by_path.insert(node.path.as_str(), node.index);
        }
    }

    for b_node in before {
        if matched_before[b_node.index].is_some() {
            continue;
        }
        let Some(&a_idx) = after_by_path.get(b_node.path.as_str()) else {
            continue;
        };
        if matched_after[a_idx] {
            continue;
        }
        let a_node = &after[a_idx];
        let same_role = b_node.control_type == a_node.control_type;
        let same_name = b_node.name == a_node.name;
        let has_matching_nonempty_name =
            same_name && b_node.name.as_deref().is_some_and(|n| !n.trim().is_empty());

        if require_same_identity {
            if same_role && same_name {
                matched_before[b_node.index] = Some((a_idx, MatchStrategy::ExactPathAndIdentity));
                matched_after[a_idx] = true;
            }
        } else {
            // Never pair two nodes at the same path when both carry distinct
            // non-empty automation IDs (those are distinct controls, e.g. one
            // removed and another inserted at the same slot).
            let distinct_ids = matches!(
                (&b_node.automation_id, &a_node.automation_id),
                (Some(b_id), Some(a_id)) if b_id != a_id
            );
            // Allow root-to-root matching or same-role / same-nonempty-name mutation.
            let is_root = b_node.depth == 0 && a_node.depth == 0;
            if is_root || (!distinct_ids && (same_role || has_matching_nonempty_name)) {
                matched_before[b_node.index] = Some((a_idx, MatchStrategy::ExactPath));
                matched_after[a_idx] = true;
            }
        }
    }
}

fn match_siblings(
    before: &[FlatNode],
    after: &[FlatNode],
    matched_before: &mut [Option<(usize, MatchStrategy)>],
    matched_after: &mut [bool],
    max_match_distance_px: f64,
) {
    // Group unmatched `after` nodes by their parent index.
    let mut after_by_parent: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
    for node in after {
        if !matched_after[node.index] {
            after_by_parent
                .entry(node.parent_index)
                .or_default()
                .push(node.index);
        }
    }

    // Sub-pass 4a: Same paired parent + exact (control_type, non-empty name).
    for b_node in before {
        if matched_before[b_node.index].is_some() {
            continue;
        }
        let Some(b_name) = b_node.name.as_deref().filter(|n| !n.trim().is_empty()) else {
            continue;
        };
        let target_after_parent = mapped_parent(b_node.parent_index, matched_before);
        let Some(candidates) = after_by_parent.get(&target_after_parent) else {
            continue;
        };
        if let Some(&a_idx) = candidates.iter().find(|&&idx| {
            !matched_after[idx]
                && after[idx].control_type == b_node.control_type
                && after[idx].name.as_deref() == Some(b_name)
        }) {
            matched_before[b_node.index] = Some((a_idx, MatchStrategy::SiblingIdentity));
            matched_after[a_idx] = true;
        }
    }

    // Sub-pass 4b: Same paired parent + same control_type + closest bounds within budget.
    if max_match_distance_px <= 0.0 {
        return;
    }
    for b_node in before {
        if matched_before[b_node.index].is_some() {
            continue;
        }
        let Some(b_rect) = b_node.bounds else {
            continue;
        };
        let target_after_parent = mapped_parent(b_node.parent_index, matched_before);
        let Some(candidates) = after_by_parent.get(&target_after_parent) else {
            continue;
        };
        let mut best: Option<(usize, f64)> = None;
        for &a_idx in candidates {
            if matched_after[a_idx] || after[a_idx].control_type != b_node.control_type {
                continue;
            }
            let Some(a_rect) = after[a_idx].bounds else {
                continue;
            };
            let dist = rect_center_distance(b_rect, a_rect);
            if dist <= max_match_distance_px {
                let replace = match best {
                    None => true,
                    Some((_, best_dist)) => dist < best_dist,
                };
                if replace {
                    best = Some((a_idx, dist));
                }
            }
        }
        if let Some((a_idx, _)) = best {
            matched_before[b_node.index] = Some((a_idx, MatchStrategy::SiblingGeometry));
            matched_after[a_idx] = true;
        }
    }
}

fn mapped_parent(
    before_parent: Option<usize>,
    matched_before: &[Option<(usize, MatchStrategy)>],
) -> Option<usize> {
    before_parent.and_then(|p_idx| matched_before.get(p_idx).and_then(|m| m.map(|(a, _)| a)))
}

fn rect_center_distance(a: Rect, b: Rect) -> f64 {
    let ax = a.x + a.width * 0.5;
    let ay = a.y + a.height * 0.5;
    let bx = b.x + b.width * 0.5;
    let by = b.y + b.height * 0.5;
    (bx - ax).hypot(by - ay)
}

fn compute_drifts(
    before: &FlatNode,
    after: &FlatNode,
    options: &TreeDiffOptions,
) -> Vec<AttributeDrift> {
    let mut drifts = Vec::new();

    if before.name != after.name {
        drifts.push(AttributeDrift::NameChanged {
            before: before.name.clone(),
            after: after.name.clone(),
        });
    }
    if before.control_type != after.control_type {
        drifts.push(AttributeDrift::ControlTypeChanged {
            before: before.control_type.clone(),
            after: after.control_type.clone(),
        });
    }
    if before.automation_id != after.automation_id {
        drifts.push(AttributeDrift::AutomationIdChanged {
            before: before.automation_id.clone(),
            after: after.automation_id.clone(),
        });
    }
    if before.enabled != after.enabled {
        drifts.push(AttributeDrift::EnabledChanged {
            before: before.enabled,
            after: after.enabled,
        });
    }

    if let Some(delta) =
        compute_bounds_delta(before.bounds, after.bounds, options.bounds_tolerance_px)
    {
        drifts.push(AttributeDrift::BoundsShifted(delta));
    }

    let before_states: BTreeSet<&str> = before
        .states
        .iter()
        .map(String::as_str)
        .filter(|s| *s != state::DISABLED)
        .collect();
    let after_states: BTreeSet<&str> = after
        .states
        .iter()
        .map(String::as_str)
        .filter(|s| *s != state::DISABLED)
        .collect();
    let added_states: Vec<String> = after_states
        .difference(&before_states)
        .map(|s| (*s).to_string())
        .collect();
    let removed_states: Vec<String> = before_states
        .difference(&after_states)
        .map(|s| (*s).to_string())
        .collect();
    if !added_states.is_empty() || !removed_states.is_empty() {
        drifts.push(AttributeDrift::StateChanged {
            added: added_states,
            removed: removed_states,
        });
    }

    if options.track_value_changes && before.value != after.value {
        drifts.push(AttributeDrift::ValueChanged {
            before: before.value.clone(),
            after: after.value.clone(),
        });
    }

    if before.path != after.path {
        drifts.push(AttributeDrift::PathMoved {
            before_path: before.path.clone(),
            after_path: after.path.clone(),
        });
    }

    drifts
}

fn compute_bounds_delta(
    before: Option<Rect>,
    after: Option<Rect>,
    tolerance_px: f64,
) -> Option<BoundsDelta> {
    let tol = tolerance_px.max(0.0);
    match (before, after) {
        (None, None) => None,
        (Some(b), Some(a)) => {
            let dx = round4(a.x - b.x);
            let dy = round4(a.y - b.y);
            let dw = round4(a.width - b.width);
            let dh = round4(a.height - b.height);
            let max_axis = dx.abs().max(dy.abs()).max(dw.abs()).max(dh.abs());
            if max_axis <= tol {
                return None;
            }
            Some(BoundsDelta {
                dx,
                dy,
                dw,
                dh,
                displacement_px: round4(dx.hypot(dy)),
                max_axis_delta_px: round4(max_axis),
                before: Some(b),
                after: Some(a),
            })
        }
        (b, a) => Some(BoundsDelta {
            dx: 0.0,
            dy: 0.0,
            dw: 0.0,
            dh: 0.0,
            displacement_px: 0.0,
            max_axis_delta_px: 0.0,
            before: b,
            after: a,
        }),
    }
}

fn is_breaking_drift(drift: &AttributeDrift) -> bool {
    matches!(
        drift,
        AttributeDrift::ControlTypeChanged { .. }
            | AttributeDrift::AutomationIdChanged { .. }
            | AttributeDrift::NameChanged { .. }
            | AttributeDrift::EnabledChanged { .. }
    )
}

fn compute_penalty(drifts: &[AttributeDrift]) -> f64 {
    let mut penalty = 0.0f64;
    for drift in drifts {
        penalty += match drift {
            AttributeDrift::ControlTypeChanged { .. } => 0.60,
            AttributeDrift::AutomationIdChanged { .. } => 0.60,
            AttributeDrift::NameChanged { .. } => 0.40,
            AttributeDrift::EnabledChanged { .. } => 0.30,
            AttributeDrift::BoundsShifted(delta) => {
                if delta.before.is_none() || delta.after.is_none() {
                    0.20
                } else if delta.max_axis_delta_px >= 64.0 {
                    0.25
                } else if delta.max_axis_delta_px >= 16.0 {
                    0.15
                } else {
                    0.08
                }
            }
            AttributeDrift::PathMoved { .. } => 0.15,
            AttributeDrift::StateChanged { .. } => 0.10,
            AttributeDrift::ValueChanged { .. } => 0.05,
        };
    }
    penalty.clamp(0.0, 1.0)
}

fn classify_grade(
    score: f64,
    added_count: usize,
    removed_count: usize,
    breaking_change_count: usize,
) -> StabilityGrade {
    if score >= 0.95 && added_count == 0 && removed_count == 0 && breaking_change_count == 0 {
        StabilityGrade::Stable
    } else if score >= 0.80 && breaking_change_count == 0 {
        StabilityGrade::MinorDrift
    } else if score >= 0.50 {
        StabilityGrade::ModerateDrift
    } else {
        StabilityGrade::BreakingChange
    }
}

fn round4(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
#[path = "tree_diff_tests.rs"]
mod tests;
