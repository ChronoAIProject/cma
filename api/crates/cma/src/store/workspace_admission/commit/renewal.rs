//! Renew canonical Workspace custody and its ordinary claim in the same transaction.

use super::*;
use crate::store::work_publication::{workspace::classify_guard_miss, FenceError};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use cma_core_store::operation_rules::workspace_renewal_rules::{
    workspace_renewal_action, WorkspaceRenewalAction as Action,
    WorkspaceRenewalObservation as Observation,
};
use cma_core_store::work_lease_renewal::rules::{renewal_deadline, RenewalDeadline};
use cma_core_store::workspace_numbered_renewal;
use layer2_core::sandbox::store::WorkLeaseGrant;
pub(in crate::store) use workspace_numbered_renewal::{
    live_workspace_operation_claim, operation_binding_matches,
};

// formal: blocked — Execute the Core Store renewal actions on the same session and return the original grant or refusal. | MongoDB driver, clock and task-local publication scope | The action uses the actual parent observation, held claim and terminal commit result. | store::work_publication::authority_mongo_tests::workspace::workspace_reused_renewal_fences_again_after_known_abort
pub(in crate::store) async fn renew_workspace_claim(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    requested_until: &str,
    short: bool,
) -> Result<Option<layer2_core::sandbox::store::WorkLeaseGrant>, SandboxStoreError> {
    use crate::store::work_publication::{
        renewal_parent_is_covered, retry_workspace_write, workspace_deadline,
    };
    use layer2_core::sandbox::store::{WorkAuthority, WORK_RENEW_SECONDS};
    use std::time::Duration;
    use tokio::time::Instant;

    type Seen<'a> =
        Observation<&'a ActiveOpLease, Document, WorkLeaseGrant, FenceError, mongodb::error::Error>;

    let deadline = match renewal_deadline(short) {
        RenewalDeadline::Short => workspace_deadline(claimed)?
            .map(|until| until.min(Instant::now() + Duration::from_secs(WORK_RENEW_SECONDS))),
        RenewalDeadline::Legacy => None,
    };
    retry_workspace_write(deadline, "renewal", || async {
        let reuse_parent_fence = short && renewal_parent_is_covered(store, claimed)?;
        let mut session = store.client.start_session().await?;
        start_transaction(&mut session).await.map_err(|error| {
            match error.get_custom::<SandboxStoreError>().cloned() {
                Some(refusal) => FenceError::Domain(refusal),
                None => FenceError::Driver(error),
            }
        })?;
        let outcome = async {
            let parent = match workspace_renewal_action(Seen::ParentCoverage(reuse_parent_fence)) {
                Action::VerifyScopedAuthority => Seen::ScopedAuthority(
                    WorkAuthority::current().map(|_| ()).map_err(Into::into),
                ),
                Action::FenceParent => Seen::ParentFence(
                    crate::store::work_lease_parent::fence_parent_transaction(
                        store, claimed, &mut session,
                    ).await,
                ),
                _ => unreachable!("parent coverage selects a parent authority check"),
            };
            match workspace_renewal_action(parent) {
                Action::Abort(result) => return result,
                Action::ReadClaim => {}
                _ => unreachable!("parent authority either refuses or admits the claim read"),
            }

            let identity = crate::store::work_claim_authority::workspace_claim(claimed)
                .map_err(Into::into);
            match workspace_renewal_action(Seen::Claim {
                identity,
                numbered: claimed.operation_lease(),
                short,
            }) {
                Action::RenewNumbered(operation, identity) => {
                    match renew_workspace_operation(
                        store, claimed, operation, identity, requested_until, &mut session,
                    ).await? {
                        NumberedRenewal::Applied(grant) => Ok(Some(grant)),
                        NumberedRenewal::Refused(outcome) => {
                            tracing::debug!(workspace_id = %claimed.id, ?outcome, "Workspace operation renewal refused");
                            Ok(None)
                        }
                    }
                }
                Action::RenewLegacyGrant(identity) => {
                    crate::store::work_lease_renewal::grant_in_transaction(
                        &store.workspaces, legacy_renewal_filter(identity), requested_until, &mut session,
                    ).await
                }
                Action::RenewLegacyExpiry(identity) => {
                    crate::store::work_lease_renewal::renew(
                        &store.workspaces, legacy_renewal_filter(identity), requested_until,
                        Some(&mut session),
                    ).await
                    .map(|grant| {
                        grant.map(|expires_at| WorkLeaseGrant {
                            expires_at,
                            valid_for: Duration::ZERO,
                        })
                    })
                    .map_err(FenceError::Domain)
                }
                Action::Abort(result) => result,
                _ => unreachable!("the claim chooses the renewal write or returns its refusal"),
            }
        }
        .await;
        match workspace_renewal_action(Seen::Write(outcome)) {
            Action::Commit(grant) => {
                let outcome = commit_transaction(&mut session).await;
                match workspace_renewal_action(Seen::Commit { grant, outcome }) {
                    Action::Grant(grant) => Ok(Some(grant)),
                    Action::Retry(error) => Err(FenceError::Driver(error)),
                    Action::Unavailable(error) => {
                        Err(SandboxStoreError::Unavailable(error.to_string()).into())
                    }
                    _ => unreachable!("a commit yields a grant, retry or original error"),
                }
            }
            Action::Abort(result) => {
                if let Err(error) = session.abort_guarded().await {
                    tracing::warn!(%error, "Workspace renewal abort was not acknowledged");
                }
                result
            }
            _ => unreachable!("a renewal write commits a grant or aborts"),
        }
    })
    .await
}

// formal: no decision — Require both numbered fields to remain absent for a legacy renewal.
fn legacy_renewal_filter(identity: Document) -> Document {
    doc! {"$and": [identity, {
        "op_lease": {"$exists": false},
        "workspace_operation_claim": {"$exists": false},
    }]}
}

#[derive(Debug)]
pub(in crate::store) enum NumberedRenewal {
    Applied(WorkLeaseGrant),
    Refused(TransitionOutcome),
}

pub(in crate::store) async fn renew_workspace_operation(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    operation: &ActiveOpLease,
    identity: mongodb::bson::Document,
    requested_until: &str,
    session: &mut mongodb::ClientSession,
) -> Result<NumberedRenewal, FenceError> {
    use cma_core_store::work_lease_renewal::RenewalError;

    let grant = workspace_numbered_renewal::renew_workspace_operation(
        &store.workspaces,
        claimed,
        operation,
        identity,
        requested_until,
        session,
        crate::store::work_schema::versions,
        |id, fence, status, predicate| {
            lifecycle_admission_filter(id, Some(fence), status, predicate)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        },
    )
    .await
    .map_err(|error| match error {
        RenewalError::Domain(error) => FenceError::Domain(error),
        RenewalError::Driver(error) => FenceError::Driver(error),
    })?;
    if let Some(grant) = grant {
        return Ok(NumberedRenewal::Applied(grant));
    }
    let outcome = classify_guard_miss(store, session, claimed, operation)
        .await
        .map_err(|error| match error {
            GuardedWriteError::Invalid(detail) => {
                FenceError::Domain(SandboxStoreError::Corrupt(detail))
            }
            GuardedWriteError::Mongo(error) => FenceError::Driver(error),
        })?;
    Ok(NumberedRenewal::Refused(outcome))
}
