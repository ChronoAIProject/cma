//! Runtime evidence for settling an already accepted prompt.
use cma_runtime_wire::{
    stale_turn::{StaleTurnHold, StaleTurnSeal, StaleTurnTarget},
    wire::v4::StaleTurnStopRequest,
};

pub struct StaleTurnEvidence {
    pub seal: StaleTurnSeal,
    pub bytes_read: usize,
}

/// Only an adapter that can authenticate the exact producer's durable seal may
/// implement this capability. Observation cannot dispatch or cancel input, and
/// a cancelled read cannot leave a detached probe running.
#[async_trait::async_trait]
pub trait StaleTurnProducer: Send + Sync {
    /// Refuse late input only when this exact stream has never admitted the
    /// prompt. A producer without that history must leave the turn untouched.
    // formal: no decision — Return the original unconditional unsupported disposition.
    async fn decline_unwritten(
        &self,
        _request: &StaleTurnStopRequest,
        _max_evidence_bytes: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        Err(StaleTurnHold::Unsupported)
    }

    /// Stop reading producer evidence at the supplied cumulative byte bound.
    async fn observe_stale_turn_seal(
        &self,
        target: &StaleTurnTarget,
        max_evidence_bytes: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold>;

    /// Submit one exact stop with the same admitted key on every retry and takeover.
    /// The caller must first revalidate ownership and eligibility.
    /// Acknowledgement only confirms submission. Observe the ordered result separately.
    // formal: no decision — Return the original unconditional unsupported disposition.
    async fn request_stale_turn_stop(
        &self,
        _request: &StaleTurnStopRequest,
    ) -> Result<(), StaleTurnHold> {
        Err(StaleTurnHold::Unsupported)
    }
}
