//! Durable idempotency claims shared by side-effecting public operations.

pub use cma_types::operation::{
    valid_idempotency_key, OperationClaim, OperationReservation, StoreError,
};

/// Durable, subject-scoped operation claims and opaque replay outcomes.
#[async_trait::async_trait]
pub trait OperationStore: Send + Sync {
    async fn reserve(&self, claim: &OperationClaim) -> Result<OperationReservation, StoreError>;
    /// Reserve a claim and report whether an expired completed outcome was
    /// removed to acquire it.
    async fn reserve_detailed(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        self.reserve(claim)
            .await
            .map(|reservation| (reservation, false))
    }
    async fn complete(&self, claim: &OperationClaim, outcome: Vec<u8>) -> Result<(), StoreError>;

    /// Whether this operation store shares the backing `operation_claims`
    /// collection with a folded command reservation transaction.
    fn supports_folded_command_claim(&self) -> bool {
        false
    }
}
