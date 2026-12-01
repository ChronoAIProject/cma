//! Give competing command admissions time to commit without extending authority.
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, CommandReservation, CommandReservationResult,
};

use super::super::member_write_diagnostics::driver_code;
use super::super::sandbox_mongo::{
    abort_with_acknowledgment, commit_transaction, is_confirmed_body_retry, start_transaction,
    CommitOutcome, MongoSandboxStore,
};
use super::{reserve, ApplyError};

use std::time::Duration;
use tokio::time::Instant;

pub(super) struct CommandAdmissionRetries {
    deadline: Instant,
    attempt: u32,
}

impl CommandAdmissionRetries {
    pub(super) fn new(authority_deadline: Option<Instant>) -> Self {
        Self::with_deadline(authority_deadline, None)
    }

    pub(super) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(super) fn with_deadline(
        authority_deadline: Option<Instant>,
        retry_deadline: Option<Instant>,
    ) -> Self {
        let ceiling = Instant::now() + Duration::from_secs(5);
        let budget = retry_deadline.map_or(ceiling, |deadline| deadline.min(ceiling));
        Self {
            deadline: authority_deadline.map_or(budget, |deadline| deadline.min(budget)),
            attempt: 0,
        }
    }

    // Wait only between complete, retryable attempts. Never cancel an active
    // transaction or interrupt ambiguous-commit handling to enforce this budget.
    pub(super) async fn next(&mut self) -> bool {
        let now = Instant::now();
        if now >= self.deadline {
            return false;
        }
        if self.attempt == 0 {
            self.attempt = 1;
            return true;
        }
        let backoff = 5_u64 << (self.attempt - 1).min(4);
        let delay = Duration::from_millis(backoff).min(self.deadline - now);
        tokio::time::sleep(delay).await;
        self.attempt = self.attempt.saturating_add(1);
        Instant::now() < self.deadline
    }
}

pub(super) async fn reserve_command(
    store: &MongoSandboxStore,
    request: &CommandReservation,
) -> Result<CommandReservationResult, CommandLedgerError> {
    let mut retries = CommandAdmissionRetries::new(request.authority_deadline);
    let mut transient_abort = false;
    while retries.next().await {
        request.require_current_authority()?;
        let mut session = store
            .client
            .start_session()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let result = match reserve::apply(store, request, &mut session).await {
            Ok(result) => result,
            Err(ApplyError::Domain(error)) => {
                if error == CommandLedgerError::Conflict
                    && request.binding.is_none()
                    && request.envelope.continuation.is_none()
                {
                    abort_with_acknowledgment(&mut session)
                        .await
                        .map_err(|_| CommandLedgerError::Unavailable)?;
                    tracing::info!(agent_hash = %request.admission_agent_hash(),
                        transaction_disposition = "precommit_abort_acknowledged",
                        "Command admission transaction refused");
                    return Err(CommandLedgerError::KnownAborted);
                }
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                if is_confirmed_body_retry(&error) {
                    transient_abort = true;
                    tracing::info!(agent_hash = %request.admission_agent_hash(),
                        driver_code = driver_code(&error),
                        transaction_disposition = "body_retry",
                        "Command admission transaction refused");
                    continue;
                }
                return Err(CommandLedgerError::Unavailable);
            }
        };
        if let Err(error) = request.require_current_authority() {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                let (command, disposition) = match &result {
                    CommandReservationResult::Created(command) => (command, "admitted"),
                    CommandReservationResult::Existing(command) => (command, "replay"),
                };
                tracing::debug!(
                    agent_hash = %request.admission_agent_hash(),
                    command_id = %command.receipt.envelope.command_id,
                    response_id = ?command.receipt.response_id,
                    fingerprint = %command.receipt.envelope.request_fingerprint,
                    admitted_at = %command.receipt.admitted_at,
                    command_order = command.receipt.agent_order,
                    disposition,
                    status = ?command.status,
                    "Confirmed command receipt"
                );
                return Ok(result);
            }
            CommitOutcome::Retry(error) => {
                transient_abort = true;
                tracing::info!(agent_hash = %request.admission_agent_hash(),
                    driver_code = driver_code(&error),
                    transaction_disposition = "commit_retry",
                    "Command admission transaction refused");
                continue;
            }
            // Nothing has executed. Never acknowledge an unconfirmed
            // reservation or discard its permanent idempotency identity.
            outcome @ (CommitOutcome::Unknown(_) | CommitOutcome::Failed(_)) => {
                tracing::info!(agent_hash = %request.admission_agent_hash(),
                    transaction_disposition = if matches!(outcome, CommitOutcome::Unknown(_)) {
                        "commit_unknown"
                    } else {
                        "commit_failed"
                    },
                    "Command admission transaction refused");
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(
        if transient_abort
            && request.binding.is_none()
            && request.envelope.continuation.is_none()
            && matches!(
                request.envelope.command,
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
            )
        {
            CommandLedgerError::Unavailable
        } else {
            CommandLedgerError::Conflict
        },
    )
}

#[cfg(test)]
pub(super) async fn exercise_replay_race() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use layer2_core::budget::OwnerBudget;
    use layer2_core::sandbox::agent_io::{AgentCommand, AgentCommandStore};
    use layer2_core::sandbox::store::SandboxStore as _;
    use layer2_core::RuntimeCapabilities;
    use layer2_core::RuntimeCapability::{Conversation, Interrupt, Usage};
    use mongodb::bson::doc;

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_replay");
    let mut agent = ready_agent(&parent, "agt_command_replay");
    agent.capabilities = RuntimeCapabilities::new([Conversation, Usage, Interrupt]);
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    super::lane_records::configure_test_budget(&store, &agent.owner, 100).await;

    let stores = [
        store,
        MongoSandboxStore::open(&client, &name).await.unwrap(),
        MongoSandboxStore::open(&client, &name).await.unwrap(),
    ];
    let results = futures_util::future::join_all((0..20).map(|index| {
        stores[index % stores.len()].reserve_command(request(&agent, &parent, "same-key"))
    }))
    .await
    .into_iter()
    .collect::<Result<Vec<_>, _>>()
    .unwrap();
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, CommandReservationResult::Created(_)))
            .count(),
        1,
    );
    let original = record(results[0].clone());
    assert!(results.into_iter().all(|result| record(result) == original));

    let store = &stores[0];
    for status in [super::records::ADMITTED, super::records::PENDING_STARTUP] {
        store
            .agent_commands
            .update_one(
                doc! {"_id": original.receipt.envelope.command_id.as_str()},
                doc! {"$set": {"status": status, "record.status": status}},
            )
            .await
            .unwrap();
        let mut replay = request(&agent, &parent, "same-key");
        replay.queue_capacity = 1;
        assert_eq!(
            store.reserve_command(replay).await.unwrap(),
            CommandReservationResult::Existing(Box::new(original.clone())),
        );
        let mut newcomer = request(&agent, &parent, "full-queue");
        newcomer.queue_capacity = 1;
        assert_eq!(
            store.reserve_command(newcomer).await,
            Err(CommandLedgerError::QueueFull)
        );
    }

    let mut mismatch = request(&agent, &parent, "same-key");
    mismatch.envelope.command = AgentCommand::message("A different input.");
    mismatch.envelope.request_fingerprint = mismatch.envelope.command.fingerprint().unwrap();
    assert_eq!(
        store.reserve_command(mismatch).await,
        Err(CommandLedgerError::IdempotencyConflict),
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    assert_eq!(
        store.model_budget.count_documents(doc! {}).await.unwrap(),
        2
    );
    let owner = store
        .model_budget
        .find_one(doc! {"_id": format!("owner:{}", agent.owner)})
        .await
        .unwrap()
        .unwrap();
    let budget: OwnerBudget =
        mongodb::bson::deserialize_from_document(owner.get_document("record").unwrap().clone())
            .unwrap();
    assert_eq!((budget.reserved, budget.spent), (100, 0));
    client.database(&name).drop().await.unwrap();
}

#[cfg(test)]
pub(super) async fn exercise_revive_release() {
    use super::binding::{CommandReviveOperation, PauseAdmission, ReviveSettlement};
    use super::lane_records::take_over_fixture_lease;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome,
    };
    use layer2_core::sandbox::agent_io::AgentCommandStore as _;
    use layer2_core::sandbox::agent_io::AgentResponseStatus;
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
    use layer2_core::sandbox::store::SandboxStore as _;
    use mongodb::bson::doc;

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_revive_contract");
    let agent = ready_agent(&parent, "agt_command_revive_contract");
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    let mut pending = Vec::new();
    for key in ["first", "second"] {
        pending.push(record(
            store
                .reserve_command(request(&agent, &parent, key))
                .await
                .unwrap(),
        ));
    }
    let pause = ActiveOpLease::successor(
        None,
        "previous-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    let operation = |op_id, op_fence| CommandReviveOperation {
        sandbox_id: &parent.id,
        op_id,
        op_fence,
    };
    let mut reviving = parent.clone();
    use layer2_core::sandbox::{SandboxReviveCause, SandboxWorkState, SandboxWorkStep};
    reviving.status = layer2_core::sandbox::SandboxStatus::Paused;
    reviving.runtime = None;
    reviving.work = SandboxWorkState::new(SandboxWorkStep::None, parent.updated_at.clone());
    reviving.lifecycle.home = Some(Box::new(
        crate::store::sandbox_unpublished_recovery::mongo_integration_tests::home(&parent.id),
    ));
    reviving
        .begin_revive(SandboxReviveCause::AgentMessage, parent.updated_at.clone())
        .unwrap();
    let mut pausing = parent.clone();
    pausing
        .begin_pause(parent.updated_at.clone(), None)
        .unwrap();
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            mongodb::bson::serialize_to_document(&pause).unwrap(),
            doc! {"$set": fixture_sandbox_fields(&pausing)},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: pause.op_fence
        },
    );
    let mut wake = request(&agent, &pausing, "wake-after-pause");
    wake.queue_capacity = 8;
    let wake_command = record(super::reserve::apply(&store, &wake, &mut tx).await.unwrap());
    let pause_successor = take_over_fixture_lease(&store, &mut tx, &parent.id, &pause).await;
    let lease = ActiveOpLease::successor(
        Some(&pause_successor),
        "revive-receipt".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        10,
    )
    .unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            mongodb::bson::serialize_to_document(&lease).unwrap(),
            doc! {"$set": fixture_sandbox_fields(&reviving)},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: lease.op_fence
        },
    );
    for command in &pending {
        store
            .park_for_revive(
                &mut tx,
                operation(&lease.op_id, lease.op_fence),
                command.clone(),
                None,
            )
            .await
            .unwrap();
    }
    store
        .park_for_revive(
            &mut tx,
            operation(&lease.op_id, lease.op_fence),
            wake_command.clone(),
            Some(PauseAdmission {
                sandbox_id: &parent.id,
                lease: &pause_successor,
            }),
        )
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let mut join = request(&agent, &reviving, "joins-revive");
    join.queue_capacity = 8;
    let joined = record(store.reserve_command(join).await.unwrap());
    assert_eq!(
        store
            .agent_commands
            .count_documents(doc! {"status": super::records::ADMITTED})
            .await
            .unwrap(),
        4,
    );

    start_transaction(&mut tx).await.unwrap();
    let successor = take_over_fixture_lease(&store, &mut tx, &parent.id, &lease).await;
    assert_eq!(
        transition_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            successor.op_fence,
            SandboxStatus::Reviving.as_str(),
            doc! {"$set": fixture_sandbox_fields(&parent)},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    for rejected in [
        operation("other-revive", successor.op_fence),
        operation(&lease.op_id, lease.op_fence),
    ] {
        assert!(matches!(
            store
                .settle_revive(
                    &mut tx,
                    rejected,
                    &agent.id,
                    SandboxStatus::Active,
                    ReviveSettlement::Runnable,
                )
                .await,
            Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
        ));
    }
    for expected in [4, 0] {
        assert_eq!(
            store
                .settle_revive(
                    &mut tx,
                    operation(&lease.op_id, successor.op_fence),
                    &agent.id,
                    SandboxStatus::Active,
                    ReviveSettlement::Runnable
                )
                .await
                .unwrap(),
            expected,
        );
    }
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    for command in pending {
        let id = &command.receipt.envelope.command_id;
        let observed = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(observed.receipt, command.receipt);
        assert_eq!(observed.revision, command.revision + 2);
        assert_eq!(observed.status, AgentResponseStatus::Queued);
    }
    let released = store
        .get_command(&joined.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(released.receipt, joined.receipt);
    assert_eq!(released.revision, joined.revision + 1);
    assert_eq!(released.status, AgentResponseStatus::Queued);
    let woke = store
        .get_command(&wake_command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(woke.receipt, wake_command.receipt);
    assert_eq!(woke.revision, wake_command.revision + 2);
    client.database(&name).drop().await.unwrap();
}

#[cfg(test)]
fn fixture_sandbox_fields(sandbox: &layer2_core::sandbox::Sandbox) -> mongodb::bson::Document {
    sandbox.validate().unwrap();
    let mut fields = crate::store::sandboxes::sandbox_document(sandbox, 1).unwrap();
    fields.remove("_id");
    fields
}
