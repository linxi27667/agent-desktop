use crate::{Point, Rect};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenshotAnnotation {
    pub id: u32,
    pub role: String,
    pub name: String,
    pub center: Point,
    pub bounds: Rect,
}
