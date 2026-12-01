use super::{AgentAdmission, ApplyError, MongoSandboxStore, SandboxStoreError, TransactionScope};
use crate::store::agent_admission::parent_fences::advance_sandbox;
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxReviveCause, SandboxStatus, Workspace,
};
use mongodb::bson::{doc, Bson};

pub(super) async fn advance_parent_for_child(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    current: &Sandbox,
    workspace: &Workspace,
    cause: SandboxReviveCause,
    scope: &mut TransactionScope<'_>,
) -> Result<(Sandbox, Option<SandboxEventKind>), ApplyError> {
    if current.status != SandboxStatus::Paused {
        let mut next = current.clone();
        let event = admission
            .record_parent_admission(&mut next, workspace, cause, None)
            .map_err(ApplyError::Domain)?;
        advance_sandbox(store, current, &next, scope.session()).await?;
        return Ok((next, event));
    }
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let bucket = layer2_core::sandbox_shard_id(current.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| view.owner_of(bucket).map(|owner| owner.instance_id.clone()))
        .ok_or_else(|| {
            ApplyError::Domain(SandboxStoreError::Unavailable(
                "Sandbox placement unavailable".into(),
            ))
        })?;
    let row = store.sandboxes
        .find_one(doc! {"_id": current.id.as_str(), "revision": i64::try_from(current.revision).map_err(|_| conflict())?})
        .projection(doc! {"owner_epoch": 1})
        .session(scope.session())
        .await.map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let owner_epoch = match row.get("owner_epoch") {
        Some(Bson::Int32(epoch)) if *epoch > 0 => *epoch as u64,
        Some(Bson::Int64(epoch)) if *epoch > 0 => *epoch as u64,
        None | Some(Bson::Null) if current.operation_lease().is_none() => 1,
        _ => return Err(conflict()),
    };
    let key = format!("{}:{}", current.id, admission.creation_key);
    let operation_id = layer2_core::DeterministicKeyTree::ingress_scope_key(
        admission.owner.as_str(),
        "agent-child-revive",
        &key,
    );
    let (next, _) = store
        .admit_same_image_revive(
            scope.session(),
            current,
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
            crate::store::sandbox_transactions::ApplyError::Domain(error) => {
                ApplyError::Domain(error)
            }
            crate::store::sandbox_transactions::ApplyError::Driver(error) => {
                ApplyError::Driver(error)
            }
        })?;
    Ok((
        next,
        Some(SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        }),
    ))
}
