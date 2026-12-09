use super::RequestBudget;
use std::sync::Arc;

/// Releases an admitted request's byte reservation when the request is dropped.
pub(crate) struct RequestPermit {
    /// Budget that admitted this request.
    budget: Arc<RequestBudget>,

    /// Number of logical payload bytes reserved.
    bytes: u64,
}

impl RequestPermit {
    /// Attaches already reserved capacity to a request.
    pub(super) fn new(budget: Arc<RequestBudget>, bytes: u64) -> Self {
        Self { budget, bytes }
    }
}

impl Drop for RequestPermit {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}
