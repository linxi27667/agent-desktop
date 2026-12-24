use crate::Rect;

#[derive(Debug, Clone, PartialEq)]
pub struct ImageDiff {
    pub changed: bool,
    pub changed_rect: Option<Rect>,
    pub changed_cells: u32,
    pub total_cells: u32,
}
