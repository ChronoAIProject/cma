use crate::store::agent_log_segments::transaction_scope::RetirementScope;
use std::ops::ControlFlow;

use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};
use cma_am_mongo_primitives::guarded_update;

use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementReceipt};
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use crate::store::sandbox_transactions::atomic_retire::seal_in_transaction;

pub(super) async fn apply_after_snapshot(
    store: &MongoSandboxStore,
    member: &ReviewedRetirementMember,
    now: &str,
    sources: &CapturedActivities,
    scope: &mut TransactionScope<'_>,
) -> Result<(ReviewedRetirementOutcome, Option<RetirementOutcome>), ApplyError> {
    let sandbox = match scope
        .prepare_reviewed_retirement(
            store,
            ReviewEvidence {
                member,
                now,
                sources,
            },
        )
        .await?
    {
        ControlFlow::Break(outcome) => return Ok(outcome),
        ControlFlow::Continue(sandbox) => sandbox,
    };
    let op_id = format!("reviewed-retire:{}", member.member_sha256);
    let now_ms = seconds_from_rfc3339(now)
        .and_then(|seconds| seconds.checked_mul(1_000))
        .and_then(|millis| i64::try_from(millis).ok())
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let RetirementOutcome::Sealed(seal) = seal_in_transaction(
        store,
        scope,
        &RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: &op_id,
            member: store
                .agent_manager_instance
                .as_deref()
                .unwrap_or("reviewed-retirement"),
            now_ms,
        },
    )
    .await
    .map_err(|error| match error {
        crate::store::sandbox_transactions::ApplyError::Domain(error) => ApplyError::Domain(error),
        crate::store::sandbox_transactions::ApplyError::Driver(error) => ApplyError::Driver(error),
    })?
    else {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    };
    scope
        .write_reviewed_retirement_receipt(store, member, sandbox, seal)
        .await
}

pub(in crate::store) type ReviewedRetirementResult =
    (ReviewedRetirementOutcome, Option<RetirementOutcome>);

pub(in crate::store) struct ReviewEvidence<'a> {
    member: &'a ReviewedRetirementMember,
    now: &'a str,
    sources: &'a CapturedActivities,
}

pub(in crate::store) async fn prepare_reviewed_retirement(
    store: &MongoSandboxStore,
    evidence: ReviewEvidence<'_>,
    session: &mut ClientSession,
) -> Result<ControlFlow<ReviewedRetirementResult, Sandbox>, ApplyError> {
    let ReviewEvidence {
        member,
        now,
        sources,
    } = evidence;
    use ReviewedRetirementOutcome::{Accepted, NotEligible, ObserveExisting};
    let document = store
        .sandboxes
        .find_one(doc! { "_id": member.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let sandbox = read_sandbox(&document).map_err(ApplyError::Domain)?;
    let op_id = format!("reviewed-retire:{}", member.member_sha256);
    match classify(member, &sandbox, &document).map_err(ApplyError::Domain)? {
        Candidate::Accepted(receipt) => {
            let seal = replay_seal(&document, &sandbox, &op_id).map_err(ApplyError::Domain)?;
            return Ok(ControlFlow::Break((Accepted(receipt), seal)));
        }
        Candidate::Existing => return Ok(ControlFlow::Break((ObserveExisting, None))),
        Candidate::Stale => return Ok(ControlFlow::Break((NotEligible, None))),
        Candidate::Eligible => {}
    }
    let agents = store
        .core()
        .load_sandbox_agents(&sandbox.id, session, Read::find, read_agent)
        .await?;
    if !fence_eligibility(store, member, &sandbox, &agents, sources, now, session).await? {
        return Ok(ControlFlow::Break((NotEligible, None)));
    }
    Ok(ControlFlow::Continue(sandbox))
}

pub(in crate::store) async fn write_reviewed_retirement_receipt(
    store: &MongoSandboxStore,
    member: &ReviewedRetirementMember,
    sandbox: Sandbox,
    seal: RetirementReceipt,
    session: &mut ClientSession,
) -> Result<ReviewedRetirementResult, ApplyError> {
    use ReviewedRetirementOutcome::Accepted;
    let aggregate = store
        .sandboxes
        .find_one(doc! { "_id": sandbox.id.as_str() })
        .projection(doc! { "last_seq": 1, "revision": 1 })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let counter = |field| {
        aggregate
            .get_i64(field)
            .ok()
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| {
                ApplyError::Domain(SandboxStoreError::Corrupt(format!(
                    "invalid reviewed retirement {field}"
                )))
            })
    };
    let receipt = ReviewedRetirementReceipt {
        batch_sha256: member.batch_sha256.clone(),
        member_sha256: member.member_sha256.clone(),
        guard_sha256: member.fingerprint().map_err(ApplyError::Domain)?,
        sandbox_id: sandbox.id,
        accepted_revision: counter("revision")?,
        event_sequence: counter("last_seq")?,
    };
    let value = mongodb::bson::serialize_to_bson(&receipt).map_err(|_| {
        ApplyError::Domain(SandboxStoreError::Corrupt(
            "invalid retirement receipt".into(),
        ))
    })?;
    let written = guarded_update!(
        &store.sandboxes,
        session,
        receipt.sandbox_id.as_str(),
        seal.op_fence,
        "retiring",
        doc! { "$set": { RECEIPT_FIELD: value } },
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(error) => ApplyError::Domain(SandboxStoreError::Corrupt(error)),
    })?;
    if written != TransitionOutcome::Applied {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok((Accepted(receipt), Some(RetirementOutcome::Sealed(seal))))
}
