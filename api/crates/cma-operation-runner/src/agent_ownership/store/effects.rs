//! Tie one effect to the owners that its task or its Sandbox checkpoint captured.
//!
//! Every function takes the optional store. Without one, Agent ownership is off
//! and there is no owner to fence.

use super::{admission::MemberWriteError, *};
use crate::agent_ownership::{
    effect_owner_rules::{
        authority_state, claim_has_epoch, owned_effect_needs_permit, owner_covers,
        permit_is_missing, AuthorityState,
    },
    execution_authority, execution_owner, observed_transport,
};
use mongodb::error::Error;
use std::collections::BTreeSet;

/// The Agent field that carries the owner epoch of its work claim.
pub const WORK_EPOCH: &str = "agent_manager_work_epoch";

/// Name the members whose permits the caller must hold before it fences again.
pub enum CapturedFenceError<E> {
    NeedMembers(Vec<String>),
    Fence(FenceError<E>),
}

/// The members of the captured owners that wait for a permit, each one once.
// formal: core — Name each captured member that needs a permit. | task-local observations and BTreeSet | The checkpoint captured one owner for each Agent. | agent_ownership::member_turns::member_needs_permit
pub fn captured_members<'a>(
    admission: Option<&MemberAdmission>,
    agents: impl Iterator<Item = &'a AgentId>,
) -> Vec<String> {
    let mut members = BTreeSet::new();
    for token in agents.filter_map(observed_transport) {
        if admission::uses_admission(admission, &token.instance_id) {
            members.insert(token.instance_id);
        }
    }
    members.into_iter().collect()
}

/// The captured owner of every Agent. An Agent without one is a conflict.
// formal: no decision — Collect the captured owner of each Agent and refuse the first missing one.
fn captured_owners<'a, E: MemberWriteError>(
    agents: impl Iterator<Item = &'a AgentId>,
) -> Result<Vec<OwnershipToken>, CapturedFenceError<E>> {
    agents
        .map(|agent| observed_transport(agent).ok_or_else(E::conflict))
        .collect::<Result<_, _>>()
        .map_err(FenceError::Domain)
        .map_err(CapturedFenceError::Fence)
}

/// The member whose permit an effect of the running task needs. A named Agent
/// must be the one that the task owns.
// formal: core — Name the member of the running task's owner if its effect needs that member's permit. | task-local authority | The task captured its owner when it started. | agent_ownership::effect_owner_rules::owned_effect_needs_permit
pub fn effect_member(
    admission: Option<&MemberAdmission>,
    agent: Option<&AgentId>,
) -> Option<String> {
    let owner = execution_owner()?;
    let agent = agent.unwrap_or(&owner.agent_id);
    let owned = Some(owner.agent_id.as_str());
    let admitted = admission.map(MemberAdmission::member);
    if owned_effect_needs_permit(owned, agent.as_str(), &owner.instance_id, admitted) {
        Some(owner.instance_id)
    } else {
        None
    }
}

/// Fence the running task's own Agent in the caller's transaction.
// formal: core — Fence the Agent only under the owner that the running task captured for it. | task-local authority and MongoDB driver | The fence writes in the same transaction. | agent_ownership::effect_owner_rules::owner_covers
pub async fn fence_effect<S: OwnershipSession, E: From<FenceError<S::StoreError>>>(
    ownership: Option<&MongoAgentOwnership<S>>,
    agent: &AgentId,
    session: &mut ClientSession,
    unread: impl Fn(Error) -> E,
) -> Result<(), E> {
    let Some(ownership) = ownership else {
        return Ok(());
    };
    let owner = execution_owner();
    let owned = owner.as_ref().map(|owner| owner.agent_id.as_str());
    if !owner_covers(owned, agent.as_str()) {
        return Err(FenceError::Domain(S::StoreError::conflict()).into());
    }
    ownership
        .fence_owners(owner.as_slice(), session, unread)
        .await
}

/// An adoption snapshot requires the same Agent authority as publication.
/// Its checks grant no permission to publish outside this transaction.
// formal: core — Require the running task's current authority over the Agent, then its stored owner. | task-local authority and MongoDB driver | The snapshot of the transaction supplies the rows. The validity is read only after a yes; a no is passed forward and the rule decides from every part. | agent_ownership::effect_owner_rules::authority_state
pub async fn require_effect_owner<S: OwnershipSession>(
    ownership: Option<&MongoAgentOwnership<S>>,
    agent: &AgentId,
    session: &mut ClientSession,
) -> Result<(), FenceError<S::StoreError>> {
    let Some(ownership) = ownership else {
        return Ok(());
    };
    let authority = execution_authority();
    let owned = authority.as_ref().map(|own| own.token.agent_id.as_str());
    // Reading the validity records an expiry, so read it only for this Agent.
    let current = owner_covers(owned, agent.as_str())
        && authority.as_ref().is_some_and(|own| own.is_current());
    match (authority_state(owned, agent.as_str(), current), &authority) {
        (AuthorityState::Current, Some(own)) => {
            ownership.check_in_session(&own.token, session).await
        }
        _ => Err(FenceError::Domain(S::StoreError::conflict())),
    }
}

/// Revalidate the task's captured owner epoch inside a snapshot transaction
/// without contending on the shared manager member write fence. A task without
/// an authority over the Agent has nothing to revalidate.
// formal: core — Refuse a revoked authority over the Agent and check a current one against its stored owner. | task-local authority and MongoDB driver | The snapshot of the transaction supplies the rows. The validity is read only after a yes; a no is passed forward and the rule decides from every part. | agent_ownership::effect_owner_rules::authority_state
pub async fn verify_effect_owner<S: OwnershipSession>(
    ownership: Option<&MongoAgentOwnership<S>>,
    agent: &AgentId,
    session: &mut ClientSession,
) -> Result<(), FenceError<S::StoreError>> {
    let authority = execution_authority();
    let owned = authority.as_ref().map(|own| own.token.agent_id.as_str());
    // Reading the validity records an expiry, so read it only for this Agent.
    let current = owner_covers(owned, agent.as_str())
        && authority.as_ref().is_some_and(|own| own.is_current());
    match (
        authority_state(owned, agent.as_str(), current),
        &authority,
        ownership,
    ) {
        (AuthorityState::Revoked, _, _) => Err(FenceError::Domain(S::StoreError::conflict())),
        (AuthorityState::Current, Some(own), Some(ownership)) => {
            ownership.check_in_session(&own.token, session).await
        }
        _ => Ok(()),
    }
}

/// Stamp a work claim with the epoch of the running task's owner.
// formal: core — Write the owner epoch only for the Agent that the running task owns. | task-local authority and BSON | An epoch that MongoDB cannot store is a conflict. | agent_ownership::effect_owner_rules::owner_covers
pub fn stamp_work_owner<S: OwnershipSession>(
    ownership: Option<&MongoAgentOwnership<S>>,
    agent: &AgentId,
    fields: &mut Document,
) -> Result<(), S::StoreError> {
    if ownership.is_none() {
        return Ok(());
    }
    let owner = execution_owner();
    let owned = owner.as_ref().map(|owner| owner.agent_id.as_str());
    match &owner {
        Some(owner) if owner_covers(owned, agent.as_str()) => {
            let epoch = i64::try_from(owner.epoch).map_err(|_| S::StoreError::conflict())?;
            fields.insert(WORK_EPOCH, epoch);
            Ok(())
        }
        _ => Err(S::StoreError::conflict()),
    }
}

/// Whether the stored work claim still belongs to the running task's owner.
///
/// A successor must not wait for an old owner's 18-minute lifecycle claim.
/// Persisting its new claim fences both owner epoch and Agent revision.
// formal: core — Keep a claim only if the exact Agent revision carries the epoch of the live owner. | task-local authority and MongoDB driver | The owner is checked in the store before the row is read. | agent_ownership::effect_owner_rules::claim_has_epoch
pub async fn keeps_work_claim<S: OwnershipSession>(
    ownership: Option<&MongoAgentOwnership<S>>,
    agents: &Collection<Document>,
    agent: &AgentId,
    revision: i64,
) -> Result<bool, S::StoreError> {
    let Some(ownership) = ownership else {
        return Ok(true);
    };
    let Some(owner) = execution_owner() else {
        return Err(S::StoreError::conflict());
    };
    if !owner_covers(Some(owner.agent_id.as_str()), agent.as_str()) {
        return Err(S::StoreError::conflict());
    }
    match ownership.check_owner(&owner).await {
        Ok(()) => {}
        Err(OwnershipError::Unavailable(detail)) => return Err(S::StoreError::unavailable(detail)),
        Err(_) => return Err(S::StoreError::conflict()),
    }
    let row = agents
        .find_one(doc! {"_id": agent.as_str(), "revision": revision})
        .await
        .map_err(|error| S::StoreError::unavailable(error.to_string()))?
        .ok_or_else(S::StoreError::conflict)?;
    Ok(claim_has_epoch(row.get_i64(WORK_EPOCH).ok(), owner.epoch))
}

/// Fence the captured owner of every Agent in the caller's transaction.
// formal: core — Fence every captured owner once its member's permit is held. | task-local observations and MongoDB driver | The checkpoint captured one owner for each Agent. | agent_ownership::effect_owner_rules::permit_is_missing
pub async fn fence_captured<'a, S: OwnershipSession>(
    ownership: Option<&MongoAgentOwnership<S>>,
    agents: impl Iterator<Item = &'a AgentId> + Send,
    session: &mut ClientSession,
) -> Result<(), CapturedFenceError<S::StoreError>> {
    let Some(ownership) = ownership else {
        return Ok(());
    };
    let tokens = captured_owners(agents)?;
    ownership.fence_captured_tokens(tokens, session).await
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    /// One member fence covers the owners of one member. The owner update still
    /// matches every exact epoch, and a partial match aborts the entire caller
    /// transaction.
    // formal: core — Return the members whose permits the session does not hold, then fence the owners of each member. | MongoDB driver and the program's session registry | The registry names the permits that this session holds. | agent_ownership::effect_owner_rules::permit_is_missing
    pub async fn fence_captured_tokens(
        &self,
        mut tokens: Vec<OwnershipToken>,
        session: &mut ClientSession,
    ) -> Result<(), CapturedFenceError<S::StoreError>> {
        tokens.sort_by(|left, right| {
            left.instance_id
                .cmp(&right.instance_id)
                .then_with(|| left.agent_id.cmp(&right.agent_id))
                .then_with(|| left.epoch.cmp(&right.epoch))
        });
        let mut missing = BTreeSet::new();
        for token in &tokens {
            let held = S::is_admitted_for(session.id(), &token.instance_id);
            if permit_is_missing(&token.instance_id, self.admitted_member(), held) {
                missing.insert(token.instance_id.clone());
            }
        }
        if !missing.is_empty() {
            return Err(CapturedFenceError::NeedMembers(
                missing.into_iter().collect(),
            ));
        }
        for group in tokens.chunk_by(|a, b| a.instance_id == b.instance_id) {
            self.fence_owners(group, session, FenceError::Driver)
                .await
                .map_err(CapturedFenceError::Fence)?;
        }
        Ok(())
    }
}
