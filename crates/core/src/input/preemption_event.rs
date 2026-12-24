#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreemptionEvent {
    pub kind: &'static str,
    pub detail: String,
}
