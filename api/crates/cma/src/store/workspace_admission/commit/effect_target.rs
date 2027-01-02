//! Pin the runtime and removal victims for Workspace effects.

use super::*;
use cma_am_mongo_primitives::guarded::transition_with_fence_where;
pub(in crate::store) use cma_core_store::workspace_effect_target::effect_runtime_target;
use cma_core_store::workspace_effect_target::prepare_workspace_effect;
use cma_operation_runner::fenced_timeout::remove_workspace_rules::removal_pin_children;
use cma_operation_runner::workspace::displacement::NativeWorkspacePin;
use cma_operation_runner::workspace::native_pin::{
    native_capture_required, select_native_workspace_pin, NativePinObservation,
};
use layer2_core::sandbox::{lifecycle::MajorOpKind, Agent};
use mongodb::bson;

pub(in crate::store) async fn pin_effect_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
) -> Result<(), SandboxStoreError> {
    match pin_effect_target_outcome(store, claimed, lease, parent, removal_agents).await? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => {
            Err(SandboxStoreError::Conflict)
        }
    }
}

pub(in crate::store) async fn pin_effect_target_outcome(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
) -> Result<TransitionOutcome, SandboxStoreError> {
    pin_target(store, claimed, lease, parent, removal_agents, None, false).await
}

pub(in crate::store) async fn pin_initialization_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    pod: Option<&layer3_adapter::RetainedRuntimePod>,
) -> Result<(), SandboxStoreError> {
    match pin_target(store, claimed, lease, parent, &[], pod, true).await? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => {
            Err(SandboxStoreError::Conflict)
        }
    }
}

pub(in crate::store) const WORKSPACE_PREDECESSOR_POD: &str = "workspace_effect_predecessor_pod_v1";

async fn pin_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
    pod: Option<&layer3_adapter::RetainedRuntimePod>,
    sends_initialization: bool,
) -> Result<TransitionOutcome, SandboxStoreError> {
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::WorkAuthority;

    WorkAuthority::current()?;
    let effect = prepare_workspace_effect(
        claimed,
        lease,
        parent,
        crate::store::work_publication::workspace::effect_parent_status,
        crate::store::work_publication::parent,
    )?;
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut tx = store.client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut tx).await.map_err(unavailable)?;
    let locked = store
        .sandboxes
        .find_one_and_update(
            effect.parent_filter,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .session(&mut tx)
        .await
        .map_err(unavailable)?;
    let Some(locked) = locked else {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    };
    let current = crate::store::sandboxes::read_sandbox(&locked)?;
    if crate::store::work_publication::workspace::effect_parent_status(claimed, &current)?
        != effect.parent_status
        || current.credential.key_generation != parent.credential.key_generation
        || current.operation_lease() != parent.operation_lease()
        || effect_runtime_target(lease, &current)? != effect.target
    {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    }
    let mut filters = effect.filters;
    let mut fields = doc! {"workspace_effect_target": effect.target};
    let native_member = current
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .map(|native| native.sandbox_uid.as_str());
    if native_capture_required(sends_initialization, native_member) {
        if let Err(error) = pin_native_initialization(
            store,
            &mut tx,
            claimed,
            &current,
            lease,
            pod,
            &mut filters,
            &mut fields,
        )
        .await
        {
            let _ = tx.abort_guarded().await;
            return Err(error);
        }
    }
    if lease.op_kind == MajorOpKind::RemoveWorkspace {
        let children = read_claimed_removal_children(store, claimed, &mut tx)
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
            })?;
        let mut observed: Vec<_> = removal_agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect();
        observed.sort_unstable();
        let mut current: Vec<_> = children
            .agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect();
        current.sort_unstable();
        if !removal_pin_children(&current, &observed, children.is_terminal()) {
            let _ = tx.abort_guarded().await;
            return Err(SandboxStoreError::Conflict);
        }
        children
            .lock(&store.agents, &store.worktrees, claimed, &mut tx)
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
            })?;
        filters.push(doc! {"workspace_removal_victims": children.identities()});
    }
    let outcome = transition_with_fence_where(
        &store.workspaces,
        &mut tx,
        claimed.id.as_str(),
        lease.op_fence,
        effect.status,
        doc! {"$and": filters},
        doc! {"$set": fields},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
        GuardedWriteError::Mongo(error) => unavailable(error),
    })?;
    if outcome != TransitionOutcome::Applied {
        let _ = tx.abort_guarded().await;
        return Ok(outcome);
    }
    match commit_transaction(&mut tx).await {
        CommitOutcome::Committed => Ok(outcome),
        CommitOutcome::Retry(error)
        | CommitOutcome::Unknown(error)
        | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}

// formal: blocked — Observe the stored target and qualified capture under the same claim as the pin write. | MongoDB transaction and BSON | Apply select_native_workspace_pin to the exact target and complete captured Pod fields. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::native_initialization_pins_the_pod_before_sending
async fn pin_native_initialization(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    claimed: &Workspace,
    parent: &layer2_core::sandbox::Sandbox,
    lease: &ActiveOpLease,
    pod: Option<&layer3_adapter::RetainedRuntimePod>,
    filters: &mut Vec<Document>,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    use crate::store::work_publication::workspace::displacement::{
        project_captured_pod, read_capture_for_effect, workspace_pod_for_effect,
    };

    let corrupted = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let target = fields
        .get_document("workspace_effect_target")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let prior = store
        .workspaces
        .find_one(doc! {"_id": claimed.id.as_str()})
        .projection(doc! {"workspace_effect_target": 1, (WORKSPACE_PREDECESSOR_POD): 1})
        .session(&mut *tx)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    let old_target = prior.get("workspace_effect_target");
    let old_capture = prior.get(WORKSPACE_PREDECESSOR_POD);
    let stored = read_capture_for_effect(&prior, parent, target, &lease.op_id)?;
    let fresh = match pod {
        Some(pod) => Some(NativePinObservation {
            pod: project_captured_pod(&lease.op_id, pod),
            matches_target: workspace_pod_for_effect(parent, target, &lease.op_id, pod)?,
        }),
        None => None,
    };
    let plan = select_native_workspace_pin(
        old_target.map(|old| old.as_document() == Some(target)),
        stored
            .as_ref()
            .map(|stored| project_captured_pod(&lease.op_id, stored)),
        fresh,
    );
    match plan {
        NativeWorkspacePin::SaveCapture => {
            let pod = pod.ok_or(SandboxStoreError::Conflict)?;
            let encoded = bson::serialize_to_document(pod).map_err(corrupted)?;
            fields.insert(
                WORKSPACE_PREDECESSOR_POD,
                doc! {"operation": &lease.op_id, "pod": encoded},
            );
        }
        NativeWorkspacePin::ReuseCapture => {}
        NativeWorkspacePin::WaitForCapture => {
            return Err(SandboxStoreError::Unavailable(
                "Workspace initialization is waiting for its Runtime Pod".into(),
            ));
        }
        NativeWorkspacePin::Refuse => return Err(SandboxStoreError::Conflict),
    }
    for (field, old) in [
        ("workspace_effect_target", old_target),
        (WORKSPACE_PREDECESSOR_POD, old_capture),
    ] {
        filters.push(match old {
            None => doc! {(field): {"$exists": false}},
            Some(old) => doc! {"$expr": {"$eq": [format!("${field}"), {"$literal": old.clone()}]}},
        });
    }
    Ok(())
}
