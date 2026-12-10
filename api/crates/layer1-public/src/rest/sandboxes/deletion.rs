//! Owner-facing Sandbox deletion with folded atomic operation-claim fast path.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::account_deletion::AccountDeletionError;
use layer2_core::sandbox::store::{DirectRetireWithClaim, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxServiceError};
use layer2_core::{Caller, Capability, OperationClaim, SandboxId};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::super::idempotency::{decode_response, IdempotencyKey, IdempotencyProblem, RETENTION};
use super::super::instances::{execute_empty_command, HierarchyState};
use super::super::instances_openapi_shapes::SandboxView;
use super::super::instances_problem::HierarchyProblem;
use super::super::RequestFailure;

const DELETE_EXECUTION_LEASE: Duration = Duration::from_secs(2 * 60);

#[derive(Serialize)]
struct RecordedDeleteResponse {
    status: u16,
    headers: Vec<(String, Vec<u8>)>,
    body: Vec<u8>,
}

pub(super) async fn remove(
    state: HierarchyState,
    caller: Caller,
    id: String,
    key: IdempotencyKey,
) -> Response {
    if !caller.authorization.allows(Capability::DeleteOwnSandbox) {
        return HierarchyProblem::Forbidden.into_response();
    }
    let key = match key.required() {
        Ok(key) => key,
        Err(problem) => return problem.into_response(),
    };
    let operation = format!("sandbox:delete:{id}");
    let key_value = key.value().expect("required idempotency key").to_owned();
    let claim = OperationClaim::new(
        caller.subject.clone(),
        operation.clone(),
        key_value,
        Sha256::digest([]).into(),
        SystemTime::now() + DELETE_EXECUTION_LEASE,
        RETENTION,
    );
    let sandbox_id = SandboxId(id.clone());
    match state
        .sandboxes
        .delete_with_claim(
            &caller,
            &sandbox_id,
            &claim,
            Arc::new(encode_delete_accepted),
        )
        .await
    {
        Ok(DirectRetireWithClaim::Completed(outcome)) => {
            return match decode_response(&outcome) {
                Ok(response) => response,
                Err(error) => RequestFailure::from(error).into_response(),
            };
        }
        Ok(DirectRetireWithClaim::FingerprintMismatch) => {
            return IdempotencyProblem::Reused.into_response();
        }
        Ok(DirectRetireWithClaim::Fallback) => {}
        Err(SandboxServiceError::AccountDeletionInProgress) => {
            return account_deletion_in_progress_response();
        }
        Err(error) => return HierarchyProblem::sandbox(error).into_response(),
    }
    let command_state = state.clone();
    let command_caller = caller.clone();
    execute_empty_command(
        &state,
        &caller,
        Capability::DeleteOwnSandbox,
        key,
        operation,
        move || async move {
            let sandbox = command_state
                .sandboxes
                .delete(&command_caller, &SandboxId(id))
                .await
                .map_err(HierarchyProblem::sandbox)?;
            Ok((StatusCode::ACCEPTED, Json(SandboxView::from(&sandbox))).into_response())
        },
    )
    .await
}

fn account_deletion_in_progress_response() -> Response {
    let mut response = super::super::account_deletion_problem(AccountDeletionError::InProgress);
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

fn encode_delete_accepted(sandbox: &Sandbox) -> Result<Vec<u8>, SandboxStoreError> {
    let body = serde_json::to_vec(&SandboxView::from(sandbox))
        .map_err(|error| SandboxStoreError::Corrupt(format!("operation outcome body: {error}")))?;
    serde_json::to_vec(&RecordedDeleteResponse {
        status: StatusCode::ACCEPTED.as_u16(),
        headers: vec![("content-type".to_owned(), b"application/json".to_vec())],
        body,
    })
    .map_err(|error| SandboxStoreError::Corrupt(format!("operation outcome encoding: {error}")))
}
