use crate::PreemptionEvent;

pub trait PreemptionGuard: Send + Sync {
    fn triggered(&self) -> Option<PreemptionEvent>;
}
