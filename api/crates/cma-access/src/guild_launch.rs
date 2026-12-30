//! Resource authority carried by an owner's Guild launch grant. The caller
//! has already proved the grant; this checks what the grant is used on.

use cma_types::{
    resource_access::{AccessError, ResourceCapability, ResourceOwner, ResourceTarget},
    Authorization, Caller, SubjectId,
};

use crate::{
    rules::{guild_launch_target, require_guild_launch_owner},
    AccessDecision,
};

#[async_trait::async_trait]
pub trait GuildLaunchResources: Sync {
    type Snapshot: Send;
    type Error: From<AccessError>;

    async fn require_standing(&self, owner: &SubjectId) -> Result<(), Self::Error>;
    async fn read_snapshot(&self, target: &ResourceTarget) -> Result<Self::Snapshot, Self::Error>;
    fn snapshot_owner(
        snapshot: &Self::Snapshot,
        target: &ResourceTarget,
    ) -> Result<ResourceOwner, Self::Error>;
}

pub struct GuildLaunchAuthorization<S> {
    pub snapshot: S,
    pub decision: AccessDecision,
    pub caller: Caller,
}

/// Send or interrupt on the owner's Agent, or wake that Agent's Sandbox.
/// The command store binds interrupts to the turn the same grant began.
// formal: blocked — Check the target and capability, owner standing, and live personal ownership in order. | async_trait GuildLaunchResources and Authorization::none | guild_launch_target and require_guild_launch_owner prove the exact refusals. AccessDecision::guild_launch retains only the selected capability; the returned caller carries no ordinary capabilities. | guild_launch::guild_grant_checks_scope_and_standing_before_authorizing
pub async fn authorize_guild_launch<R: GuildLaunchResources>(
    resources: &R,
    owner: &SubjectId,
    target: &ResourceTarget,
    capability: ResourceCapability,
) -> Result<GuildLaunchAuthorization<R::Snapshot>, R::Error> {
    let capability = guild_launch_target(target, capability)?;
    let decision = AccessDecision::guild_launch(capability);
    resources.require_standing(owner).await?;
    let snapshot = resources.read_snapshot(target).await?;
    require_guild_launch_owner(owner, &R::snapshot_owner(&snapshot, target)?)?;
    Ok(GuildLaunchAuthorization {
        snapshot,
        decision,
        caller: Caller::new(owner.clone(), Authorization::none()),
    })
}
