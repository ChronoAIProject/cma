//! Admit the same-image parent revival that a Workspace admission needs.

use super::*;
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
use crate::store::sandbox_transactions::ApplyError as LifecycleApplyError;
use cma_core_store::workspace_revival::{prepare_workspace_revival, record_workspace_revival};
use layer2_core::sandbox::Sandbox;
use layer2_core::sandbox_shard_id;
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
    let revival = prepare_workspace_revival(
        sandbox,
        row,
        admission.workspace.id.as_str(),
        cma_core_store::sandbox_transactions::receiver_incarnation::read_epoch,
    )
    .map_err(ApplyError::Domain)?;
    let (reviving, _) = store
        .admit_same_image_revive(
            session,
            sandbox,
            SameImageRevive {
                operation_id: &revival.operation_id,
                owner_member: &member,
                owner_epoch: revival.owner_epoch,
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
    record_workspace_revival(
        &store.sandboxes,
        session,
        sandbox,
        row,
        reviving.status,
        &admission.event_at,
    )
    .await
}
