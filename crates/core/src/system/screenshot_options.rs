use crate::ImageFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenshotOptions {
    pub format: ImageFormat,
    pub max_edge: Option<u32>,
    pub mask_passwords: bool,
    pub annotate: bool,
}

impl Default for ScreenshotOptions {
    fn default() -> Self {
        Self {
            format: ImageFormat::Png,
            max_edge: None,
            mask_passwords: true,
            annotate: false,
        }
    }
}
