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
            CommitOutcome::Committed => return Ok(result),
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
    use crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use layer2_core::budget::{
        BudgetPolicy, BudgetSettings, OwnerBudget, OwnerBudgetPolicy, PlatformBudgetPolicy,
    };
    use layer2_core::sandbox::agent_io::{AgentCommand, AgentCommandStore};
    use layer2_core::sandbox::store::SandboxStore as _;
    use layer2_core::{PlatformSettings, RuntimeCapabilities, RuntimeCapability};
    use mongodb::bson::{doc, serialize_to_bson};

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_replay");
    let mut agent = ready_agent(&parent, "agt_command_replay");
    agent.capabilities =
        RuntimeCapabilities::new([RuntimeCapability::Conversation, RuntimeCapability::Usage]);
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    let settings = PlatformSettings {
        model_budget: BudgetSettings {
            enabled: true,
            platform: Some(PlatformBudgetPolicy {
                period_cap: 10_000,
                period_start: "2026-01-01T00:00:00Z".into(),
                period_end: "2100-01-01T00:00:00Z".into(),
                warning_percent: 80,
                stop_percent: 100,
                protected_reserve: 0,
                lag_allowance: 0,
                cloud: None,
            }),
            owners: vec![OwnerBudgetPolicy {
                owner: agent.owner.clone(),
                policy: BudgetPolicy {
                    owner_day_limit: 100,
                    turn_limit: 100,
                    max_calls_per_turn: 10,
                    day_timezone: "UTC".into(),
                    input_token_units: 1,
                    output_token_units: 1,
                    max_unobserved_units: 1,
                    usage_timeout_seconds: 60,
                },
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    store
        .budget_settings
        .replace_one(
            doc! {"_id": "platform"},
            doc! {
                "_id": "platform",
                "revision": 1_i64,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "settings": serialize_to_bson(&settings).unwrap(),
            },
        )
        .upsert(true)
        .await
        .unwrap();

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

    let mut mismatch = request(&agent, &parent, "same-key");
    mismatch.envelope.command = AgentCommand::message("A different input.");
    mismatch.envelope.request_fingerprint = mismatch.envelope.command.fingerprint().unwrap();
    let store = &stores[0];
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
