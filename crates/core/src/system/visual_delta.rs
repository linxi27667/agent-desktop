use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisualDelta {
    pub changed: bool,
    pub changed_ratio: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_scroll_dy_px: Option<i32>,
    pub patch_size: u32,
    pub elapsed_ms: u64,
}
