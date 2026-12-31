//! Bind the advance of the Sandbox above a new Agent to this application.
use super::{AgentAdmission, ApplyError, MongoSandboxStore, TransactionScope};
use crate::store::{
    agent_log_segments::startup_failure::{append_event, meter_saved},
    sandbox_controls::atomic_pause_revive::SameImageRevive,
    sandbox_transactions::ApplyError as LifecycleApplyError,
    sandboxes::sandbox_replacement_fields,
};
use cma_core_store::agent_admission::parent::{ChildParent, ChildRevival};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, Sandbox, SandboxEvent, SandboxReviveCause, Workspace,
};
use layer2_core::SandboxId;
use mongodb::ClientSession;

pub(super) async fn advance_parent_for_child(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    current: &Sandbox,
    workspace: &Workspace,
    cause: SandboxReviveCause,
    scope: &mut TransactionScope<'_>,
) -> Result<(Sandbox, Option<SandboxEvent>), ApplyError> {
    let parent = ChildParent {
        store,
        core: store.core(),
        replacement_fields: sandbox_replacement_fields,
        member: placement,
        revive,
        append_event,
        record_saved: meter_saved,
    };
    parent
        .advance(admission, current, workspace, cause, scope)
        .await
}

fn placement(store: &MongoSandboxStore, sandbox: &SandboxId) -> Option<String> {
    let bucket = layer2_core::sandbox_shard_id(sandbox.as_str());
    store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| view.owner_of(bucket).map(|owner| owner.instance_id.clone()))
}

fn revive<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut ClientSession,
    current: &'a Sandbox,
    revival: ChildRevival<'a>,
) -> BoxFuture<'a, Result<(Sandbox, ActiveOpLease), LifecycleApplyError>> {
    Box::pin(store.admit_same_image_revive(
        session,
        current,
        SameImageRevive {
            operation_id: revival.operation_id,
            owner_member: revival.owner_member,
            owner_epoch: revival.owner_epoch,
            cause: revival.cause,
            at: revival.at,
            pending_followup_update: None,
        },
    ))
}
