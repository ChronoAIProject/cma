//! Stage the same-image parent revival in the Workspace admission transaction.

use super::*;
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
use crate::store::sandbox_mongo::unsigned;
use crate::store::sandbox_transactions::ApplyError as LifecycleApplyError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
use mongodb::bson::Document;

pub(super) async fn stage_workspace_revival(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    sandbox: &Sandbox,
    row: &Document,
    admission: &WorkspaceAdmission,
    cause: SandboxReviveCause,
) -> Result<SandboxEvent, ApplyError> {
    let shard = sandbox_shard_id(sandbox.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| {
            view.owner_of(shard)
                .map(|member| member.instance_id.clone())
        })
        .ok_or_else(|| {
            ApplyError::Domain(SandboxStoreError::Unavailable(
                "Workspace revival placement is unavailable".into(),
            ))
        })?;
    let owner_epoch = match row.get("owner_epoch") {
        Some(Bson::Int32(epoch)) => i64::from(*epoch),
        Some(Bson::Int64(epoch)) => *epoch,
        None | Some(Bson::Null) if sandbox.operation_lease().is_none() => 1,
        _ => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    };
    let owner_epoch = u64::try_from(owner_epoch)
        .ok()
        .filter(|epoch| *epoch > 0)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let operation_id = DeterministicKeyTree::new(
        sandbox.id.as_str(),
        admission.workspace.id.as_str(),
        sandbox.revision,
    )
    .supervisor_operation_key("workspace-admission.revive")
    .to_string();
    let (reviving, _) = store
        .admit_same_image_revive(
            session,
            sandbox,
            SameImageRevive {
                operation_id: &operation_id,
                owner_member: &member,
                owner_epoch,
                cause,
                at: &admission.event_at,
                pending_followup_update: None,
            },
        )
        .await
        .map_err(|error| match error {
            LifecycleApplyError::Domain(error) => ApplyError::Domain(error),
            LifecycleApplyError::Driver(error) => ApplyError::Driver(error),
        })?;

    // Revive already appended the status event. Keep creation activity and
    // the event receipt in the same transaction as the Workspace insert.
    let conflict = || ApplyError::Domain(SandboxStoreError::SequenceConflict);
    let seq = row
        .get_i64("last_seq")
        .ok()
        .and_then(|seq| seq.checked_add(1))
        .ok_or_else(conflict)?;
    let updated = store
        .sandboxes
        .update_one(
            doc! { "_id": sandbox.id.as_str(), "status": "reviving", "last_seq": seq },
            doc! { "$set": { "record.last_activity_at": &admission.event_at } },
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if updated.matched_count != 1 {
        return Err(conflict());
    }
    Ok(SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: unsigned(seq, "sandbox event sequence")
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
        appended_at: admission.event_at.clone(),
        kind: SandboxEventKind::StatusChanged {
            from: sandbox.status,
            to: reviving.status,
        },
    })
}
