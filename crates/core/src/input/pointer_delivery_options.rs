#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PointerDeliveryOptions {
    pub window_id: Option<String>,
    pub background_post: bool,
    pub verify_visual: bool,
}
