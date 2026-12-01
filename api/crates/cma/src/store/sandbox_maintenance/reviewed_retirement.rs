//! Read and fence the exact inactivity evidence for a reviewed retirement.

use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::sandbox::reviewed_retirement::{
    ReviewedRetirementMember, ReviewedRetirementOutcome, ReviewedRetirementReceipt,
};
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind, SandboxStatus};
use layer2_core::{seconds_from_rfc3339, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::evidence::{self, scoped::CapturedActivities, LogValidation};
use super::transaction::ApplyError;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::agent_log_integrity::IntegrityFailurePolicy;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::lifecycle_execution::load_sandbox_agents;
use crate::store::native_retirement_action::{
    retryable_body_error, REVIEWED_RECEIPT_FIELD as RECEIPT_FIELD,
};
use crate::store::sandbox_mongo::{
    commit_transaction, CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use crate::store::sandbox_transactions::atomic_retire::{seal_in_transaction, Seal};
use crate::store::sandboxes::read_sandbox;
use crate::store::transaction_terminal::GuardedTerminal as _;

enum Candidate {
    Eligible,
    Existing,
    Accepted(ReviewedRetirementReceipt),
    Stale,
}

fn classify(
    member: &ReviewedRetirementMember,
    sandbox: &Sandbox,
    document: &Document,
) -> Result<Candidate, SandboxStoreError> {
    if !member.same_sandbox(sandbox) {
        return Ok(Candidate::Stale);
    }
    if matches!(
        sandbox.status,
        SandboxStatus::Retiring | SandboxStatus::Retired
    ) {
        let Some(receipt) = MongoSandboxStore::decode_reviewed_retirement_receipt(document)? else {
            return Ok(Candidate::Existing);
        };
        if receipt.belongs_to(member)? {
            return Ok(Candidate::Accepted(receipt));
        }
        if receipt.batch_sha256 == member.batch_sha256
            && receipt.member_sha256 == member.member_sha256
        {
            return Ok(Candidate::Stale);
        }
        return Ok(Candidate::Existing);
    }
    if document.contains_key(RECEIPT_FIELD) {
        return Err(SandboxStoreError::Corrupt(
            "reviewed retirement receipt precedes retirement".into(),
        ));
    }
    Ok(if member.matches(sandbox) {
        Candidate::Eligible
    } else {
        Candidate::Stale
    })
}

async fn fence_eligibility(
    store: &MongoSandboxStore,
    member: &ReviewedRetirementMember,
    sandbox: &Sandbox,
    agents: &[Agent],
    sources: &CapturedActivities,
    now: &str,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    if !member.validate(now)
        || evidence::queued_control(store, &sandbox.id, session).await?
        || !evidence::agent_commands_clear(store, agents, session).await?
        || !evidence::sessions::clear(store, &sandbox.id, now, session).await?
        || !evidence::legacy_log_budget::within(store, agents, Some(sources), session).await?
    {
        return Ok(false);
    }
    let Some(workspaces) = evidence::idle_workspaces(store, sandbox, session).await? else {
        return Ok(false);
    };
    let Some(cutoff) = seconds_from_rfc3339(&member.idle_before) else {
        return Ok(false);
    };
    let older = |at: &str| seconds_from_rfc3339(at).is_some_and(|at| at < cutoff);
    if agents.iter().any(|agent| {
        agent.owner != sandbox.owner
            || agent.sandbox_id != sandbox.id
            || !older(&agent.updated_at)
            || (!agent.status.is_live()
                && (agent.work.step.is_pending()
                    || agent.work.lease.is_some()
                    || agent.conversation.active_turn.is_some()
                    || !agent.conversation.queued_messages.is_empty()
                    || agent.requested_stop_reason.is_some()))
    }) || workspaces.iter().any(|workspace| {
        !older(&workspace.created_at)
            || workspace.ready_at.as_deref().is_some_and(|at| !older(at))
            || workspace.removed_at.as_deref().is_some_and(|at| !older(at))
    }) {
        return Ok(false);
    }
    let activities = evidence::live_activities_with_sources(
        store,
        agents,
        session,
        now,
        Some(sources),
        LogValidation {
            failure_policy: IntegrityFailurePolicy::ReportOnly,
            legacy_formats_checked: true,
            use_recovery_activity: false,
            certified_legacy: None,
        },
        true,
    )
    .await?;
    if !member.live_agents_are_idle(sandbox, &activities, now) {
        return Ok(false);
    }
    if activities.is_empty()
        && !layer2_core::sandbox::agentless_idle_with_children(
            sandbox,
            agents,
            &workspaces,
            now,
            seconds_from_rfc3339(now)
                .unwrap_or(cutoff)
                .saturating_sub(cutoff),
        )
    {
        return Ok(false);
    }
    evidence::fence_agents(store, agents, session).await?;
    Ok(true)
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

async fn apply(
    store: &MongoSandboxStore,
    member: &ReviewedRetirementMember,
    now: &str,
    session: &mut ClientSession,
) -> Result<(ReviewedRetirementOutcome, Option<RetirementOutcome>), ApplyError> {
    let mut scope = TransactionScope::start(session)
        .await
        .map_err(ApplyError::Driver)?;
    let sources = CapturedActivities::capture(store, &member.sandbox_id, &mut scope).await?;
    apply_after_snapshot(store, member, now, &sources, scope.release()).await
}

#[cfg(test)]
#[path = "reviewed_retirement_tests.rs"]
mod tests;

async fn apply_after_snapshot(
    store: &MongoSandboxStore,
    member: &ReviewedRetirementMember,
    now: &str,
    sources: &CapturedActivities,
    session: &mut ClientSession,
) -> Result<(ReviewedRetirementOutcome, Option<RetirementOutcome>), ApplyError> {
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
            return Ok((Accepted(receipt), seal));
        }
        Candidate::Existing => return Ok((ObserveExisting, None)),
        Candidate::Stale => return Ok((NotEligible, None)),
        Candidate::Eligible => {}
    }
    let agents = load_sandbox_agents(store, &sandbox.id, session).await?;
    if !fence_eligibility(store, member, &sandbox, &agents, sources, now, session).await? {
        return Ok((NotEligible, None));
    }
    let now_ms = seconds_from_rfc3339(now)
        .and_then(|seconds| seconds.checked_mul(1_000))
        .and_then(|millis| i64::try_from(millis).ok())
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let RetirementOutcome::Sealed(seal) = seal_in_transaction(
        store,
        session,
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

fn replay_seal(
    document: &Document,
    sandbox: &Sandbox,
    op_id: &str,
) -> Result<Option<RetirementOutcome>, SandboxStoreError> {
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    if sandbox.status != SandboxStatus::Retiring || !document.contains_key("retirement_seal") {
        return Ok(None);
    }
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(document.get("op_lease").cloned().ok_or_else(
            || SandboxStoreError::Corrupt("missing reviewed retirement lease".into()),
        )?)
        .map_err(|_| SandboxStoreError::Corrupt("invalid reviewed retirement lease".into()))?;
    if lease.op_id != op_id {
        return Err(SandboxStoreError::Corrupt(
            "reviewed retirement lineage disagrees".into(),
        ));
    }
    let seal =
        Seal::read(document, &sandbox.id, &sandbox.owner, &lease).map_err(|error| match error {
            crate::store::sandbox_transactions::ApplyError::Domain(error) => error,
            crate::store::sandbox_transactions::ApplyError::Driver(error) => unavailable(error),
        })?;
    Ok(Some(RetirementOutcome::Replayed(seal.receipt)))
}

#[test]
fn reviewed_replay_wakes_only_for_the_exact_in_flight_seal() {
    use crate::sandbox::native_retire::RetirementReceipt;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
    let mut sandbox = crate::store::sandbox_mongo_integration_tests::sandbox("sbx_reviewed_wake");
    sandbox.status = SandboxStatus::Retiring;
    let op_id = "reviewed-retire:fixture";
    let lease = ActiveOpLease::successor(
        None,
        op_id.into(),
        MajorOpKind::RetireSandbox,
        "fixture-manager".into(),
        1_000,
    )
    .unwrap();
    let receipt = RetirementReceipt {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        op_id: op_id.into(),
        op_fence: lease.op_fence,
        accepted_at_ms: 1_000,
    };
    let mut row = doc! {
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
        "retirement_seal": { "receipt": mongodb::bson::serialize_to_document(&receipt).unwrap() },
        "owner_slot_released": true,
    };
    let field = "retirement_expected_debt_groups";
    assert!(replay_seal(&row, &sandbox, op_id).is_err());
    let keys = DeterministicKeyTree::new(sandbox.id.as_str(), op_id, lease.op_fence);
    let proof = |kind| {
        doc! {
            "disposition": "no_effect", "evidence_id": keys.compensation_effect_key(kind, "no_effect", sandbox.owner.as_str()).as_str(),
        }
    };
    let groups = doc! {
        "credential": proof(CompensationDebtKind::CredentialRevoke),
        "channel": proof(CompensationDebtKind::ChannelUnbind),
        "home": proof(CompensationDebtKind::HomeStorageRelease),
    };
    row.insert(field, doc! { "home": false });
    assert!(replay_seal(&row, &sandbox, op_id).is_err());
    let mut foreign = groups.clone();
    foreign.insert("credential", proof(CompensationDebtKind::ChannelUnbind));
    row.insert(field, foreign);
    assert!(replay_seal(&row, &sandbox, op_id).is_err());
    row.insert(field, groups);
    assert_eq!(
        replay_seal(&row, &sandbox, op_id).unwrap(),
        Some(RetirementOutcome::Replayed(receipt))
    );
    assert!(replay_seal(&row, &sandbox, "reviewed-retire:foreign").is_err());
    row.insert("owner_slot_released", false);
    assert!(replay_seal(&row, &sandbox, op_id).is_err());
    sandbox.status = SandboxStatus::Retired;
    assert_eq!(replay_seal(&row, &sandbox, op_id).unwrap(), None);
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn seed_reviewed_retirement_wake_fixture(
        &self,
        sandbox_id: &str,
    ) -> ReviewedRetirementMember {
        use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
        use crate::store::sandbox_operator_mongo_integration_tests::sandbox;
        use layer2_core::sandbox::store::SandboxStore;
        use layer2_core::sandbox::SandboxWorkStep;

        let mut sandbox = sandbox(
            sandbox_id,
            "fixture-owner",
            sandbox_id,
            SandboxStatus::Active,
            "fixture-original-image",
        );
        let home = native_home(&sandbox.id);
        let runtime = sandbox.runtime.as_mut().unwrap();
        runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
        runtime.runtime_version = home
            .native_pool
            .as_ref()
            .unwrap()
            .request
            .pool
            .spec
            .image
            .uri
            .clone();
        sandbox
            .work
            .schedule(SandboxWorkStep::None, sandbox.updated_at.clone());
        let member = ReviewedRetirementMember {
            batch_sha256: "a".repeat(64),
            member_sha256: "b".repeat(64),
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            created_at: sandbox.created_at.clone(),
            revision: sandbox.revision,
            status: sandbox.status,
            last_activity_at: sandbox.last_activity_at.clone(),
            idle_before: "2026-09-17T00:00:00Z".into(),
            runtime: runtime.clone(),
            home: Box::new(home),
        };
        sandbox.lifecycle.home = Some(member.home.clone());
        self.create_sandbox(sandbox).await.unwrap();
        member
    }

    pub(in crate::store) fn decode_reviewed_retirement_receipt(
        row: &Document,
    ) -> Result<Option<ReviewedRetirementReceipt>, SandboxStoreError> {
        row.get(RECEIPT_FIELD)
            .map(|stored| {
                let invalid =
                    || SandboxStoreError::Corrupt("invalid reviewed retirement receipt".into());
                let document = stored.as_document().ok_or_else(invalid)?;
                mongodb::bson::deserialize_from_document(document.clone()).map_err(|_| invalid())
            })
            .transpose()
    }

    pub(crate) async fn admit_reviewed_retirement_with_wake(
        &self,
        member: &ReviewedRetirementMember,
        now: &str,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<ReviewedRetirementOutcome, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let (outcome, mut seal) = match apply(self, member, now, &mut session).await {
                Ok(value) => value,
                Err(error) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    match error {
                        ApplyError::Domain(error) => return Err(error),
                        ApplyError::Driver(error)
                            if retryable_body_error(&error)
                                && attempt + 1 < TRANSACTION_ATTEMPTS =>
                        {
                            continue
                        }
                        ApplyError::Driver(error) => return Err(unavailable(error)),
                    }
                }
            };
            if let Some(RetirementOutcome::Sealed(receipt)) = &seal {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => {}
                    CommitOutcome::Retry(_) if attempt + 1 < TRANSACTION_ATTEMPTS => continue,
                    CommitOutcome::Unknown(error) => {
                        let ReviewedRetirementOutcome::Accepted(review) = &outcome else {
                            return Err(SandboxStoreError::Conflict);
                        };
                        let confirmed = self
                            .confirm_retirement_seal(
                                RetirementOutcome::Replayed(receipt.clone()),
                                Some(review),
                            )
                            .await?
                            .ok_or_else(|| unavailable(error))?;
                        seal = matches!(confirmed, RetirementOutcome::Replayed(_))
                            .then_some(confirmed);
                    }
                    CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                        return Err(unavailable(error))
                    }
                }
                self.sandbox_admitted.notify_one();
            } else {
                session.abort_guarded().await.map_err(unavailable)?;
            }
            if let Some(seal) = &seal {
                wake(&member.sandbox_id, seal);
            }
            return Ok(outcome);
        }
        Err(SandboxStoreError::Unavailable(
            "reviewed retirement retries exhausted".into(),
        ))
    }

    #[cfg(test)]
    async fn admit_reviewed_retirement(
        &self,
        member: &ReviewedRetirementMember,
        now: &str,
    ) -> Result<ReviewedRetirementOutcome, SandboxStoreError> {
        std::sync::Arc::new(self.clone())
            .reviewed_retirement_with_wake(|_, _| {})
            .admit_reviewed_retirement(member, now)
            .await
    }

    pub(crate) async fn reviewed_retirement_receipt(
        &self,
        id: &SandboxId,
        batch: &str,
        member: &str,
    ) -> Result<Option<ReviewedRetirementReceipt>, SandboxStoreError> {
        let Some(document) = self
            .sandboxes
            .find_one(doc! { "_id": id.as_str() })
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let Some(receipt) = Self::decode_reviewed_retirement_receipt(&document)? else {
            return Ok(None);
        };
        if receipt.sandbox_id != *id
            || receipt.batch_sha256 != batch
            || receipt.member_sha256 != member
        {
            return Ok(None);
        }
        let after = receipt.event_sequence.checked_sub(1).ok_or_else(|| {
            SandboxStoreError::Corrupt("invalid retirement event sequence".into())
        })?;
        let events = self.sandbox_events(id, after, 1).await?;
        let exact = events.first().is_some_and(|event| {
            event.seq == receipt.event_sequence
                && matches!(
                    event.kind,
                    SandboxEventKind::StatusChanged {
                        to: SandboxStatus::Retiring,
                        ..
                    }
                )
        });
        if !exact {
            return Err(SandboxStoreError::Corrupt(
                "reviewed retirement event is unavailable".into(),
            ));
        }
        Ok(Some(receipt))
    }
}
