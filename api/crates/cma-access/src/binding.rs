//! Gateway authority used by resource authorization.

use cma_types::{AgentId, Caller};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Successful authentication exposes the exact caller and can resolve its mapped Agent.
#[async_trait::async_trait]
pub trait BindingAccessSession: Send + Sync {
    type Proof: Send + Sync;
    type Error: Send;

    fn caller(&self) -> Caller;
    async fn resolve(&self, agent: &AgentId) -> Result<Self::Proof, Self::Error>;
}

pub type AuthenticatedBinding<P, E> = Box<dyn BindingAccessSession<Proof = P, Error = E>>;

/// Authenticate from trusted credential custody and recheck grants after reads.
#[async_trait::async_trait]
pub trait BindingAccessAuthority: Send + Sync {
    type Proof: Send + Sync;
    type Error: Send;

    async fn authenticate(
        &self,
        credential: &str,
    ) -> Result<Option<AuthenticatedBinding<Self::Proof, Self::Error>>, Self::Error>;

    async fn validate(&self, proof: &Self::Proof) -> Result<(), Self::Error>;
}

use cma_types::{resource_access::ResourceOwner, SandboxId, SubjectId, WorkspaceId, WorktreeId};

/// Check custody before the gateway port can perform any lookup.
// formal: core — Use exact binding issuer, caller capability and ordinary API attribution. | rules::binding_credential
pub fn valid_binding_context(context: &crate::CallerContext) -> bool {
    let mut grants = context.caller.authorization.iter();
    crate::rules::binding_credential(
        &context.credential_source,
        &context.credential.issuer,
        grants.next(),
        grants.next(),
        &context.actor,
        context.caller.subject.as_str(),
    )
}

/// Exact resource identities observed independently from the binding principal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingLineage<'a> {
    pub owner: &'a ResourceOwner,
    pub sandbox: &'a SandboxId,
    pub workspace: &'a WorkspaceId,
    pub worktree: &'a WorktreeId,
    pub agent: &'a AgentId,
    pub agent_owner: &'a SubjectId,
}

// formal: core — Compare all six identities from the live snapshot and binding proof. | rules::binding_lineage
pub fn same_lineage(actual: BindingLineage<'_>, expected: BindingLineage<'_>) -> bool {
    crate::rules::binding_lineage(&actual, &expected)
}

use cma_types::resource_access::{AccessError, ResourceCapability, ResourceTarget};

use crate::rules::{
    binding_opening, confirm_binding_lineage, matching_binding_session, same_binding_caller,
    BindingOpeningRefusal,
};
use crate::AccessDecision;

pub struct BindingGrant<S, P> {
    pub snapshot: S,
    pub decision: AccessDecision,
    pub proof: P,
}

/// Bind the gateway's opaque proof to current owned resource data.
#[async_trait::async_trait]
pub trait BindingResources: Sync {
    type Proof: Send + Sync;
    type Error: Send + From<AccessError>;
    type Snapshot: Send + Sync;

    async fn read_binding_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<Self::Snapshot, Self::Error>;

    fn matches_binding(
        snapshot: &Self::Snapshot,
        target: &ResourceTarget,
        proof: &Self::Proof,
    ) -> Result<bool, Self::Error>;

    fn binding_identity(proof: &Self::Proof) -> (&str, u64);

    async fn require_binding_owner(
        &self,
        snapshot: &Self::Snapshot,
        target: &ResourceTarget,
    ) -> Result<(), Self::Error>;
}

// formal: blocked — Check custody, target, gateway identity, lineage, live authority, capability and owner standing in order. | BindingAccessAuthority and BindingResources async traits | binding_opening chooses the entry refusal, same_binding_caller compares the observed subject and grants, and binding_lineage checks the live and proof identities. confirm_binding_lineage preserves the exact snapshot and proof. binding_target selects the Agent without parent revival. | binding::binding_refuses_a_foreign_caller_before_resolution_and_checks_lineage_before_validation
pub async fn authorize_binding<R, E>(
    resources: &R,
    authority: Option<&dyn BindingAccessAuthority<Proof = R::Proof, Error = E>>,
    unavailable: R::Error,
    context: &crate::CallerContext,
    target: &ResourceTarget,
    capability: ResourceCapability,
) -> Result<BindingGrant<R::Snapshot, R::Proof>, R::Error>
where
    R: BindingResources,
    R::Error: From<E>,
    E: Send,
{
    let agent = crate::rules::binding_target(target);
    let ((agent_id, revive_parent), authority) =
        binding_opening(valid_binding_context(context), agent, authority).map_err(|refusal| {
            match refusal {
                BindingOpeningRefusal::Hidden => AccessError::NotFound.into(),
                BindingOpeningRefusal::Unavailable => unavailable,
            }
        })?;
    let candidate = authority
        .authenticate(&context.credential.credential_id)
        .await?;
    let session = matching_binding_session(candidate.as_ref(), |session| {
        let observed = session.caller();
        let requested_grants: Vec<_> = context.caller.authorization.iter().collect();
        let observed_grants: Vec<_> = observed.authorization.iter().collect();
        same_binding_caller(
            &context.caller.subject,
            &observed.subject,
            &requested_grants,
            &observed_grants,
        )
    })
    .ok_or(AccessError::NotFound)?;
    let proof = session.resolve(agent_id).await?;
    let snapshot = resources.read_binding_snapshot(target).await?;
    let evidence = R::matches_binding(&snapshot, target, &proof);
    let (snapshot, proof) =
        confirm_binding_lineage(evidence, snapshot, proof, || AccessError::NotFound.into())?;
    authority.validate(&proof).await?;
    let (id, generation) = R::binding_identity(&proof);
    let decision = AccessDecision::binding(id, generation, revive_parent);
    decision.require(capability)?;
    resources.require_binding_owner(&snapshot, target).await?;
    Ok(BindingGrant {
        snapshot,
        decision,
        proof,
    })
}
