use cma_types::SandboxId;

use crate::ownership::{Member, Membership, OwnershipError};

/// Resolve placement from the persisted parent and one membership sample.
pub trait ParentPlacement: Send + Sync {
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError>;
}
