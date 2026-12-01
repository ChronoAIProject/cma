use super::{sandbox_replacement_fields, ApplyError, LifecycleRejection, MaintenanceRequest};
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::{
    transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError, Sandbox};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

pub(super) async fn persist_candidate(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    current: &Sandbox,
    document: &Document,
    request: &MaintenanceRequest,
    candidate: &Sandbox,
    mut predicate: Document,
) -> Result<(), ApplyError> {
    let mut fields = sandbox_replacement_fields(candidate).map_err(ApplyError::Domain)?;
    predicate = crate::store::work_schema::query(predicate);
    if matches!(request, MaintenanceRequest::RetainedTransitionAbort { .. }) {
        let lease = current
            .in_flight_operation()
            .ok_or(ApplyError::Lifecycle(LifecycleRejection::Superseded))?;
        let raw_lease = document
            .get("op_lease")
            .cloned()
            .ok_or(ApplyError::Lifecycle(LifecycleRejection::Superseded))?;
        predicate.remove("_id");
        // Either dispatch marker means the worker may already have touched the runtime.
        predicate.extend(doc! {
            "owner": current.owner.as_str(),
            "op_lease": raw_lease,
            "owner_epoch": document.get("owner_epoch").cloned().unwrap_or(Bson::Null),
            "op_runtime_transition_permit": { "$exists": false },
            "op_revive_dispatch": { "$exists": false },
        });
        fields.insert("pending_followup_update", Bson::Null);
        return write_under_lease(
            store,
            session,
            current,
            lease,
            predicate,
            doc! { "$set": fields },
        )
        .await;
    }
    let result = store
        .sandboxes
        .update_one(
            predicate,
            crate::store::work_lease_update::replacement(fields),
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if result.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}

pub(super) async fn write_under_lease(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    lease: &ActiveOpLease,
    predicate: Document,
    mutation: Document,
) -> Result<(), ApplyError> {
    match transition_with_fence_where(
        &store.sandboxes,
        session,
        sandbox.id.as_str(),
        lease.op_fence,
        sandbox.status.as_str(),
        predicate,
        mutation,
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Invalid(message) => corrupt(message),
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
    })? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(ApplyError::Lifecycle(LifecycleRejection::StaleFence)),
        TransitionOutcome::Superseded => Err(ApplyError::Lifecycle(LifecycleRejection::Superseded)),
    }
}

pub(super) fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}
