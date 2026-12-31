//! Fence the state that a refused Agent reopen was decided on.

use super::reopen_refusal_rules::{
    refusal_owner_fence, refusal_owner_named, refused_agent_unchanged, RefusalOwnerFence,
};
use crate::conversation_checkpoint_storage;
use crate::sandbox_transactions::ApplyError;
use crate::transaction_terminal::session_is_admitted_for;
use crate::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::released_runtime::{version_in, ReleasedLane};
use layer2_core::sandbox::store::{ReopenRefusalFence, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox};
use layer3_adapter::ReleasedRuntime;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

/// A refusal is stale, or its Agent owner must be admitted first.
#[derive(Debug)]
pub enum RefusalFenceError {
    Apply(ApplyError),
    NeedMember(String),
}

impl From<ApplyError> for RefusalFenceError {
    // formal: no decision — Keep the store error unchanged.
    fn from(error: ApplyError) -> Self {
        Self::Apply(error)
    }
}

/// Ownership, release lanes and record decoders of the running store.
pub trait ReopenRefusalRecords: Sync {
    /// Whether the store records Agent owners.
    fn records_owners(&self) -> bool;

    /// Whether this member needs its own admission before it is fenced.
    fn admits_member(&self, instance: &str) -> bool;

    /// Fence the Agent owner on the transaction.
    fn fence_owner<'a>(
        &'a self,
        owner: &'a OwnershipToken,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;

    /// Whether the store records the released runtimes.
    fn records_lanes(&self) -> bool;

    /// Hold the captured release as the active one of its lane.
    fn fence_lane<'a>(
        &'a self,
        released: &'a ReleasedRuntime,
        lane: ReleasedLane,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;

    /// Decode the Agent of one row.
    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError>;
}

/// Name the owner of the refused Agent if it needs its own admission.
// formal: core — Name only an owner of this Agent whose member is admitted separately. | lifecycle_transaction::reopen_refusal_rules::refusal_owner_named
pub fn admitted_refusal_member(
    store: &impl ReopenRefusalRecords,
    refusal: &ReopenRefusalFence,
) -> Option<String> {
    refusal
        .owner
        .as_ref()
        .filter(|owner| {
            refusal_owner_named(
                owner.agent_id.as_str(),
                refusal.agent_id.as_str(),
                owner.epoch,
            ) && store.admits_member(&owner.instance_id)
        })
        .map(|owner| owner.instance_id.clone())
}

impl CoreStore {
    /// Hold every record that the refusal was decided on until it is published.
    // formal: blocked — Admit the owner, hold the release, fence the owner, then compare the Agent row on the same session. | MongoDB ClientSession, async trait and the layer2_core Agent and Sandbox types | Decided by lifecycle_transaction::reopen_refusal_rules::refusal_owner_named, lifecycle_transaction::reopen_refusal_rules::refusal_owner_fence and lifecycle_transaction::reopen_refusal_rules::refused_agent_unchanged. | unanswered_reads::a_refusal_is_fenced_before_its_agent_is_read
    pub async fn fence_reopen_refusal(
        &self,
        store: &impl ReopenRefusalRecords,
        sandbox: &Sandbox,
        refusal: &ReopenRefusalFence,
        session: &mut ClientSession,
    ) -> Result<(), RefusalFenceError> {
        let stale = || ApplyError::Domain(SandboxStoreError::Conflict);
        if let Some(member) = admitted_refusal_member(store, refusal)
            .filter(|member| !session_is_admitted_for(session.id(), member))
        {
            return Err(RefusalFenceError::NeedMember(member));
        }
        if store.records_lanes() {
            let released = refusal.released.as_ref().ok_or_else(stale)?;
            let lane = sandbox.managed_runtime_lane().ok_or_else(stale)?;
            let active = version_in(lane, released).ok_or_else(stale)?;
            if sandbox.admitted_runtime_update_target() != Some(active) {
                return Err(stale().into());
            }
            // The terminal refusal is valid only while the captured image is active.
            store.fence_lane(released, lane, &mut *session).await?;
        }
        let named = refusal.owner.as_ref().map(|owner| {
            refusal_owner_named(
                owner.agent_id.as_str(),
                refusal.agent_id.as_str(),
                owner.epoch,
            )
        });
        match (
            refusal_owner_fence(store.records_owners(), named),
            &refusal.owner,
        ) {
            (RefusalOwnerFence::Fence, Some(owner)) => {
                store.fence_owner(owner, &mut *session).await?;
            }
            (RefusalOwnerFence::Unowned, None) => {}
            _ => return Err(stale().into()),
        }

        // Every replacement-generation checkpoint commit writes the same Sandbox
        // row that parking advances, so a concurrent commit invalidates this read.
        let row = self
            .agents()
            .find_one(doc! { "_id": refusal.agent_id.as_str() })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(stale)?;
        let agent = store.read_agent(&row).map_err(ApplyError::Domain)?;
        if !refused_agent_unchanged(
            agent.sandbox_id.as_str(),
            sandbox.id.as_str(),
            agent.revision,
            refusal.agent_revision,
        ) {
            return Err(stale().into());
        }
        // An unreadable checkpoint matters only on the Agent that was refused.
        let checkpoint = conversation_checkpoint_storage::read(&row).map_err(ApplyError::Domain)?;
        if checkpoint.as_ref() != refusal.checkpoint.as_deref() {
            return Err(stale().into());
        }
        Ok(())
    }
}
