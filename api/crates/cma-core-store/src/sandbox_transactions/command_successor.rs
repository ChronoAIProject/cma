//! Select the next lifecycle operation of a Pause or Revive command.

use super::command_successor_rules::{lifecycle_admission_action, lost_revive_placement};
use super::ApplyError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::control::SandboxControlRecord;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{agent_ownership::WorkScope, sandbox_shard_id, DeterministicKeyTree};
use mongodb::bson::Document;

/// Who admits the lifecycle command.
#[derive(Clone, Copy)]
pub enum LifecycleAdmission<'a, 'm> {
    Command,
    DurableControl(&'a SandboxControlRecord),
    LostRevive(&'a WorkScope<'m>),
}

/// The member that owns one Sandbox shard in the current placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardOwner {
    pub member: String,
    pub placement_revision: u64,
}

/// Placement and the retained predecessor of the admitted record.
pub trait CommandSuccession: Sync {
    /// Read the owner once from the placement that is valid now.
    fn shard_owner(&self, shard: u16) -> Option<ShardOwner>;

    /// Number the operation after the lease retained on the record.
    fn retained_successor<'a>(
        &'a self,
        row: &'a Document,
        kind: MajorOpKind,
        operation_id: &'a str,
        member: &'a str,
    ) -> BoxFuture<'a, Result<ActiveOpLease, ApplyError>>;
}

/// Number the next operation for the member that owns the Sandbox now.
// formal: blocked — Refuse a missing placement, then a lost Revive outside its own placement, before the operation is numbered. | async trait and the layer2_core Sandbox and SandboxControlRecord types | Decided by sandbox_transactions::command_successor_rules::lost_revive_placement and sandbox_transactions::command_successor_rules::lifecycle_admission_action. | command_successor::an_operation_is_numbered_only_for_the_current_owner
pub async fn command_successor(
    store: &impl CommandSuccession,
    row: &Document,
    expected: &Sandbox,
    kind: MajorOpKind,
    authority: LifecycleAdmission<'_, '_>,
) -> Result<ActiveOpLease, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let shard = sandbox_shard_id(expected.id.as_str());
    let owner = store.shard_owner(shard).ok_or_else(|| {
        ApplyError::Domain(SandboxStoreError::Unavailable(
            "Sandbox lifecycle placement is unavailable".into(),
        ))
    })?;
    if let LifecycleAdmission::LostRevive(startup) = authority {
        if !lost_revive_placement(
            owner.placement_revision,
            &owner.member,
            startup.placement_revision,
            startup.member_instance_id,
            startup.buckets,
            shard,
        ) {
            return Err(conflict());
        }
    }
    let operation_id = match authority {
        LifecycleAdmission::DurableControl(record) => record.envelope.command_id.to_string(),
        LifecycleAdmission::LostRevive(_) => expected
            .runtime_loss_operation_id(expected.revision.checked_add(1).ok_or_else(conflict)?),
        LifecycleAdmission::Command => {
            DeterministicKeyTree::new(expected.id.as_str(), "lifecycle", expected.revision)
                .supervisor_operation_key(lifecycle_admission_action(kind))
                .to_string()
        }
    };
    store
        .retained_successor(row, kind, &operation_id, &owner.member)
        .await
}
