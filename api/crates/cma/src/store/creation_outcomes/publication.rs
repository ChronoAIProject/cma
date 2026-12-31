//! Publication of a creation result with the refusal codes and receipts of the public API.
use super::*;
pub(super) use cma_core_store::creation_publication::operation_id_sha256;
use cma_core_store::creation_publication::LinkedCreation;
pub(in crate::store) use cma_core_store::creation_publication::{
    claim_fence, claim_identity, link_operation, live_claim, transition_claimed_outcome,
    write_claimed_outcome,
};
use layer1_public::rest::AgentLifecycleFailure;
use layer2_core::sandbox::store::SandboxAdmission;

const LIFECYCLES: &str = super::super::agent_lifecycle_operations::COLLECTION;

fn linked<'a>(
    database: &'a Database,
    owner: &'a SubjectId,
    fence: &'a CreationFence,
    id: &'a str,
) -> LinkedCreation<'a> {
    LinkedCreation {
        database,
        operations: LIFECYCLES,
        owner,
        fence,
        id,
    }
}

pub(in crate::store) fn failure_update(
    id: &str,
    error: &str,
    failure: Option<AgentLifecycleFailure>,
    code: RefusalCode,
) -> Result<Document, StoreError> {
    let status =
        (code == RefusalCode::SandboxLimitReached).then_some(StatusCode::TOO_MANY_REQUESTS);
    let receipt = TerminalReceipt::from_outcome(id, None, Some(error), failure.as_ref(), status)?
        .into_bson()?;
    let mut fields = doc! { "status": "failed", "phase": "failed", "error": error,
    "lease_token": Bson::Null, "lease_expires_at": Bson::Null, "updated_at": DateTime::now(),
    "terminal_receipt": receipt };
    if let Some(failure) = failure {
        fields.insert(
            "failure",
            mongodb::bson::serialize_to_bson(&failure)
                .map_err(|error| StoreError::Malformed(error.to_string()))?,
        );
    }
    Ok(doc! {
        "$set": fields,
        "$unset": { "op_lease.holder": "", "op_lease.member_bound": "" },
    })
}

pub(in crate::store) async fn publish_sandbox(
    database: &Database,
    admission: &SandboxAdmission,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> Result<bool, mongodb::error::Error> {
    cma_core_store::creation_publication::publish_sandbox(
        database, LIFECYCLES, admission, sandbox_id, session,
    )
    .await
}

pub(super) async fn refuse_validation(
    records: &Collection<Document>,
    owner: &SubjectId,
    fence: &CreationFence,
    session: &mut ClientSession,
) -> Result<bool, mongodb::error::Error> {
    let code = RefusalCode::CreationFailed.code();
    cma_core_store::creation_publication::refuse_validation(records, owner, fence, code, session)
        .await
}

pub(super) async fn refuse_direct(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    code: RefusalCode,
) -> Result<bool, mongodb::error::Error> {
    cma_core_store::creation_publication::refuse_direct(database, owner, fence, code.code()).await
}

pub(in crate::store) async fn refuse_with_operation(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
    lease: &str,
    operation_failure: Document,
    code: RefusalCode,
) -> Result<bool, StoreError> {
    linked(database, owner, fence, id)
        .refuse(lease, operation_failure, code.code())
        .await
}

pub(in crate::store) async fn cancel_with_operation(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
    operation_failure: Document,
) -> Result<bool, StoreError> {
    linked(database, owner, fence, id)
        .cancel(operation_failure, RefusalCode::CreationCancelled.code())
        .await
}

pub(super) async fn recover_failed_operation(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
) -> Result<bool, StoreError> {
    linked(database, owner, fence, id)
        .recover_failed(RefusalCode::CreationFailed.code())
        .await
}

pub(in crate::store) async fn cancellation_committed(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
) -> Result<bool, StoreError> {
    linked(database, owner, fence, id)
        .is_refused(RefusalCode::CreationCancelled.code())
        .await
}

#[cfg(test)]
pub(in crate::store) async fn routes(store: &CreationOutcomes) -> TestRoutes {
    super::routes_with_db(store, &store.database).await
}

#[cfg(test)]
pub(in crate::store) type TestRoutes = (
    axum::Router,
    std::sync::Arc<super::super::MongoAgentLifecycleStore>,
    tokio::sync::OwnedSemaphorePermit,
);
