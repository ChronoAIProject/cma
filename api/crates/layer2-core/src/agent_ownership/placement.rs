use super::{Member, Membership, OwnershipError};
use crate::SandboxId;

pub use cma_sandbox_domain::placement::{
    AgentPlacementTarget, DuePage, ScopedCandidate, ScopedCursor, WorkScope,
};

/// Resolve placement from the persisted parent and one membership sample.
pub trait ParentPlacement: Send + Sync {
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError>;
}
