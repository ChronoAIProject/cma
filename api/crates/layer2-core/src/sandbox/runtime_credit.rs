//! Credit verdict for already authorized runtime input boundaries.

use crate::SubjectId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeCreditRefusal {
    #[error("the Sandbox owner's billing account has insufficient credits")]
    Restricted,
    #[error("owner credit standing is unavailable")]
    Unavailable,
}

#[async_trait::async_trait]
pub trait RuntimeCreditGate: Send + Sync {
    /// The caller supplies the persisted payer after its resource check.
    async fn require_runtime_credit(&self, payer: &SubjectId) -> Result<(), RuntimeCreditRefusal>;

    /// A continuing connection may read current standing without provider I/O.
    async fn require_cached_credit(&self, payer: &SubjectId) -> Result<(), RuntimeCreditRefusal>;
}
