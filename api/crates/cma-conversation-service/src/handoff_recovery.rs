//! Scope a proven owner handoff to its original request deadline.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("handoff_recovery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryAction {
    OwnerNotReady,
    CheckAccess,
    ReturnRefusal,
    DispatchRead,
    DispatchEdit,
}

// Rule — A fresh readiness observation alone determines whether to read public authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures before_access_rule(ready, result)))]
pub fn before_access(ready: bool) -> RecoveryAction {
    if ready {
        RecoveryAction::CheckAccess
    } else {
        RecoveryAction::OwnerNotReady
    }
}

// Rule — An access refusal takes precedence. Only an authorized request carrying the original edit target inserts it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures after_access_rule(authorized, write_target, result)))]
pub fn after_access(authorized: bool, write_target: bool) -> RecoveryAction {
    if !authorized {
        RecoveryAction::ReturnRefusal
    } else if write_target {
        RecoveryAction::DispatchEdit
    } else {
        RecoveryAction::DispatchRead
    }
}

// Rule — Return the original response if the recovery work finishes within its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_response_rule(completed, result)))]
pub fn recovery_response<T, E>(completed: Result<T, E>) -> Option<T> {
    match completed {
        Ok(response) => Some(response),
        Err(_) => None,
    }
}

use axum::{extract::Request, http::StatusCode, middleware::Next, response::Response};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_filesystem::FileWriteTarget;
use tokio::time::Instant;

/// The application owns readiness, reauthorization, diagnostics and the local permit.
pub trait RecoveryPort: Sync {
    type Permit;

    fn ready(&self) -> bool;
    fn authorize<'a>(
        &'a self,
        request: &'a Request,
    ) -> BoxFuture<'a, Result<Option<FileWriteTarget>, Response>>;
    fn unavailable(&self) -> Response;
    fn deadline_elapsed(&self) -> Response;
    fn record(&self, status: Option<StatusCode>);
    fn retain(&self, response: Response, permit: Self::Permit, deadline: Instant) -> Response;
}

pub struct Recovery<P> {
    pub permit: P,
    pub deadline: Instant,
    pub write_target: Option<FileWriteTarget>,
}

impl<P> Recovery<P> {
    // formal: core — Return the original response or the elapsed-deadline refusal, retaining the original permit and deadline. | handoff_recovery::recovery_response
    pub async fn run(
        self,
        destination: &impl RecoveryPort<Permit = P>,
        request: Request,
        next: Next,
    ) -> Response {
        let Self {
            permit,
            deadline,
            write_target,
        } = self;
        destination.record(None);
        let completed = tokio::time::timeout_at(
            deadline,
            recover_before_deadline(destination, request, next, write_target),
        )
        .await;
        let response = match recovery_response(completed) {
            Some(response) => response,
            None => destination.deadline_elapsed(),
        };
        destination.record(Some(response.status()));
        destination.retain(response, permit, deadline)
    }
}

// formal: core — Apply readiness and the checked access result under the caller's deadline. | handoff_recovery::after_access
async fn recover_before_deadline(
    destination: &impl RecoveryPort,
    mut request: Request,
    next: Next,
    write_target: Option<FileWriteTarget>,
) -> Response {
    if before_access(destination.ready()) == RecoveryAction::OwnerNotReady {
        return destination.unavailable();
    }
    let access = destination.authorize(&request).await;
    let plan = after_access(access.is_ok(), write_target.is_some());
    match (plan, access, write_target) {
        (RecoveryAction::ReturnRefusal, Err(response), _) => return response,
        (RecoveryAction::DispatchEdit, Ok(_), Some(target)) => {
            request.extensions_mut().insert(target);
        }
        (RecoveryAction::DispatchRead, Ok(_), None) => {}
        _ => unreachable!("recovery action must agree with observed inputs"),
    }
    next.run(request).await
}
