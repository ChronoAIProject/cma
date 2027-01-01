//! Read and fence the exact inactivity evidence for a reviewed retirement.

use layer2_core::sandbox::reviewed_retirement::{
    ReviewedRetirementMember, ReviewedRetirementOutcome, ReviewedRetirementReceipt,
};
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStoreError};
use layer2_core::sandbox::{
    agentless_idle_with_children, Agent, Sandbox, SandboxEventKind, SandboxStatus, Workspace,
};
use layer2_core::{seconds_from_rfc3339, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::evidence::{self, CapturedActivities, LogValidation};
use super::transaction::ApplyError;
use crate::sandbox::native_retire::RetirementOutcome;
use crate::store::agent_log_integrity::IntegrityFailurePolicy;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::native_retirement_action::{
    retryable_body_error, REVIEWED_RECEIPT_FIELD as RECEIPT_FIELD,
};
use crate::store::sandbox_mongo::{
    commit_transaction, CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use crate::store::sandbox_transactions::atomic_retire::Seal;
use crate::store::sandboxes::read_sandbox;
use crate::store::transaction_terminal::GuardedTerminal as _;

mod eligibility_rules;
pub(in crate::store) mod scoped;

use eligibility_rules::{
    any_agent_holds, any_workspace_holds, retirement_step, AgentRow, IdleFinding, RetirementFacts,
    RetirementStep, RowFinding, WorkspaceRow,
};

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

/// Describe one Agent row for the decision on the retirement of its Sandbox.
// formal: no decision — Carry both owners, both Sandbox IDs, the time and the open work of one Agent row.
fn agent_row<'a>(sandbox: &'a Sandbox, agent: &'a Agent) -> AgentRow<'a> {
    let conversation = &agent.conversation;
    AgentRow {
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        parent_owner: sandbox.owner.as_str(),
        parent: sandbox.id.as_str(),
        updated_at: seconds_from_rfc3339(&agent.updated_at),
        live: agent.status.is_live(),
        work_settled: agent.work.is_settled(),
        work_leased: agent.work.lease.is_some(),
        turn_active: conversation.active_turn.is_some(),
        messages_queued: !conversation.queued_messages.is_empty(),
        stop_requested: agent.requested_stop_reason.is_some(),
    }
}

/// Describe the recorded times of one Workspace row.
// formal: no decision — Carry every recorded time, and keep a text that is no time apart from an absent one.
fn workspace_row(workspace: &Workspace) -> WorkspaceRow {
    let recorded = |at: &Option<String>| at.as_deref().map(seconds_from_rfc3339);
    WorkspaceRow {
        created_at: seconds_from_rfc3339(&workspace.created_at),
        ready_at: recorded(&workspace.ready_at),
        removed_at: recorded(&workspace.removed_at),
    }
}

/// Judge every Agent and Workspace row below the Sandbox.
// formal: core — Hold the retirement when any Agent or Workspace below the Sandbox is not at rest. | Rust iterators | One held row is enough, at whatever place. Also decided by store::sandbox_maintenance::reviewed_retirement::eligibility_rules::any_workspace_holds. | store::sandbox_maintenance::reviewed_retirement::eligibility_rules::any_agent_holds
fn judge_rows(
    sandbox: &Sandbox,
    agents: &[Agent],
    workspaces: &[Workspace],
    cutoff: u64,
) -> RowFinding {
    let agents: Vec<_> = (agents.iter())
        .map(|agent| agent_row(sandbox, agent))
        .collect();
    let workspaces: Vec<_> = workspaces.iter().map(workspace_row).collect();
    RowFinding {
        agent_holds: any_agent_holds(&agents, cutoff),
        workspace_holds: any_workspace_holds(&workspaces, cutoff),
    }
}

/// Read the evidence of one reviewed retirement, and fence its Agents only when all of it allows the end.
// formal: core — Read one piece of evidence after the other until the rule refuses or fences. | MongoDB driver, Layer 2 idle evidence and the clock text | A refusal reads nothing more, and a failed read ends the transaction. | store::sandbox_maintenance::reviewed_retirement::eligibility_rules::retirement_step
async fn fence_eligibility(
    store: &MongoSandboxStore,
    member: &ReviewedRetirementMember,
    sandbox: &Sandbox,
    agents: &[Agent],
    sources: &CapturedActivities,
    now: &str,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let mut workspaces = Vec::new();
    let mut facts = RetirementFacts {
        member_valid: member.validate(now),
        cutoff: seconds_from_rfc3339(&member.idle_before),
        control_queued: None,
        commands_clear: None,
        sessions_clear: None,
        log_refusal: None,
        workspaces_settled: None,
        rows: None,
        idle: None,
    };
    loop {
        match retirement_step(&facts) {
            RetirementStep::ReadControl => {
                let queued = evidence::queued_control(store, &sandbox.id, session).await?;
                facts.control_queued = Some(queued);
            }
            RetirementStep::ReadCommands => {
                let clear = evidence::agent_commands_clear(store, agents, session).await?;
                facts.commands_clear = Some(clear);
            }
            RetirementStep::ReadSessions => {
                let clear = evidence::sessions::clear(store, &sandbox.id, now, session).await?;
                facts.sessions_clear = Some(clear);
            }
            RetirementStep::ReadLogBudget => {
                let sources = Some(sources);
                let refusal =
                    evidence::legacy_log_budget::refusal(store, agents, sources, session).await?;
                facts.log_refusal = Some(refusal);
            }
            RetirementStep::ReadWorkspaces => {
                let settled = evidence::idle_workspaces(store, sandbox, session).await?;
                facts.workspaces_settled = Some(settled.is_some());
                workspaces = settled.unwrap_or_default();
            }
            RetirementStep::JudgeRows { cutoff } => {
                facts.rows = Some(judge_rows(sandbox, agents, &workspaces, cutoff));
            }
            RetirementStep::ReadActivities { cutoff } => {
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
                let quiet_for = seconds_from_rfc3339(now)
                    .unwrap_or(cutoff)
                    .saturating_sub(cutoff);
                facts.idle = Some(IdleFinding {
                    live_agents_idle: member.live_agents_are_idle(sandbox, &activities, now),
                    agentless: activities.is_empty(),
                    agentless_idle: agentless_idle_with_children(
                        sandbox,
                        agents,
                        &workspaces,
                        now,
                        quiet_for,
                    ),
                });
            }
            RetirementStep::Fence => {
                evidence::fence_agents(store, agents, session).await?;
                return Ok(true);
            }
            RetirementStep::Refuse => return Ok(false),
        }
    }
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
    let sources = evidence::capture_activities(store, &member.sandbox_id, &mut scope).await?;
    scoped::apply_after_snapshot(store, member, now, &sources, &mut scope).await
}

#[cfg(test)]
#[path = "reviewed_retirement_tests.rs"]
mod tests;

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
