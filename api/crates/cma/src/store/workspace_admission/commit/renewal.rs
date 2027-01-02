//! Renew canonical Workspace custody and its ordinary claim in the same transaction.

use super::*;
use crate::store::work_publication::{workspace::classify_guard_miss, FenceError};
use cma_core_store::guarded::{lifecycle_admission_filter, TransitionOutcome};
use cma_core_store::workspace_numbered_renewal;
use layer2_core::sandbox::store::WorkLeaseGrant;
pub(in crate::store) use workspace_numbered_renewal::{
    live_workspace_operation_claim, operation_binding_matches,
};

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

    let deadline = if short {
        workspace_deadline(claimed)?
            .map(|until| until.min(Instant::now() + Duration::from_secs(WORK_RENEW_SECONDS)))
    } else {
        None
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
            if reuse_parent_fence {
                WorkAuthority::current()?;
            } else if !crate::store::work_lease_parent::fence_parent_transaction(
                store,
                claimed,
                &mut session,
            )
            .await?
            {
                return Ok(None);
            }

            let identity = crate::store::work_claim_authority::workspace_claim(claimed)?;
            if let Some(operation) = claimed.operation_lease() {
                return match renew_workspace_operation(
                    store, claimed, operation, identity, requested_until, &mut session,
                )
                .await?
                {
                    NumberedRenewal::Applied(grant) => Ok(Some(grant)),
                    NumberedRenewal::Refused(outcome) => {
                        tracing::debug!(workspace_id = %claimed.id, ?outcome, "Workspace operation renewal refused");
                        Ok(None)
                    }
                };
            }

            let legacy = doc! {"$and": [identity, {
                "op_lease": {"$exists": false},
                "workspace_operation_claim": {"$exists": false},
            }]};
            if short {
                crate::store::work_lease_renewal::grant_in_transaction(
                    &store.workspaces,
                    legacy,
                    requested_until,
                    &mut session,
                )
                .await
            } else {
                crate::store::work_lease_renewal::renew(
                    &store.workspaces,
                    legacy,
                    requested_until,
                    Some(&mut session),
                )
                .await
                .map(|grant| {
                    grant.map(|expires_at| WorkLeaseGrant {
                        expires_at,
                        valid_for: Duration::ZERO,
                    })
                })
                .map_err(FenceError::Domain)
            }
        }
        .await;
        match outcome {
            Ok(Some(grant)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(grant)),
                CommitOutcome::Retry(error) => Err(FenceError::Driver(error)),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(SandboxStoreError::Unavailable(error.to_string()).into())
                }
            },
            other => {
                if let Err(error) = session.abort_guarded().await {
                    tracing::warn!(%error, "Workspace renewal abort was not acknowledged");
                }
                other
            }
        }
    })
    .await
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
