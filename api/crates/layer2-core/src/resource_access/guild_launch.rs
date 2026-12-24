//! Resource authority carried by an owner's Guild launch grant. The caller
//! has already proved the grant; this checks what the grant is used on.
use super::*;
use crate::{Authorization, Caller, SubjectId};

impl ResourceAccessService {
    /// `target` must be `owner`'s own Agent, to send it the message, or that
    /// Agent's Sandbox, to wake it. The owner's account must be in standing.
    /// The result names the owner as caller but holds none of the owner's
    /// capabilities, so it authorizes nothing beyond its own decision.
    pub(crate) async fn authorize_guild_launch(
        &self,
        owner: &SubjectId,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        let decision = match (target, capability) {
            (ResourceTarget::Agent { .. }, ResourceCapability::Interact) => {
                AccessDecision::guild_launch(false)
            }
            (ResourceTarget::Sandbox { .. }, ResourceCapability::ManageSandbox) => {
                AccessDecision::guild_launch(true)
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
