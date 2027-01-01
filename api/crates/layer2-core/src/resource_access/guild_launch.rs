//! Resource authority carried by an owner's Guild launch grant. The caller
//! has already proved the grant; this checks what the grant is used on.
use super::*;
use crate::{Authorization, Caller, SubjectId};

impl ResourceAccessService {
    /// `target` must be `owner`'s own Agent, to send it the message or to
    /// interrupt the turn that message began, or that Agent's Sandbox, to
    /// wake it. Which turn may be interrupted is not decided here: the
    /// command store admits the interrupt only against a turn the same
    /// grant began. The owner's account must be in standing.
    /// The result names the owner as caller but holds none of the owner's
    /// capabilities, so it authorizes nothing beyond its own decision.
    #[doc(hidden)]
    pub async fn authorize_guild_launch(
        &self,
        owner: &SubjectId,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        let decision = match (target, capability) {
            (
                ResourceTarget::Agent { .. },
                ResourceCapability::Interact | ResourceCapability::OperateAgent,
            )
            | (ResourceTarget::Sandbox { .. }, ResourceCapability::ManageSandbox) => {
                AccessDecision::guild_launch(capability)
            }
            _ => return Err(AccessError::NotFound.into()),
        };
        self.require_account_available(owner, false).await?;
        let snapshot = self.opening_snapshot(target, None).await?;
        let personal = ResourceOwner::Person {
            subject: owner.clone(),
        };
        if snapshot.scope(target)?.owner != personal {
            return Err(AccessError::NotFound.into());
        }
        Ok(AuthorizedResource {
            snapshot,
            decision,
            caller: Caller::new(owner.clone(), Authorization::none()),
            binding: None,
        })
    }
}
