use crate::store::agent_ownership::admission::store_deadline;
use crate::store::transaction_terminal::{run_admitted, AdmittedTransaction, GuardedTerminal as _};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandWorkerStore, CommandClaim, CommandClaimRequest,
    CommandFailureCode, CommandLedgerError,
};

use super::super::sandbox_mongo::{
    commit_transaction, is_transient, CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use super::ApplyError;
use crate::store::agent_log_segments::{
    command_worker, terminal, transaction_scope::TransactionScope,
};
use crate::telemetry::command_reconcile::{self, Outcome, SettlementConfirmation};

pub(in crate::store) enum Change {
    Reconcile(layer2_core::ids::AgentCommandId),
    Claim {
        request: CommandClaimRequest,
        observed: Option<(layer2_core::ids::AgentCommandId, u64)>,
    },
    Renew {
        claim: CommandClaim,
        now: String,
        expires_at: String,
    },
    Release {
        claim: CommandClaim,
        now: String,
    },
    Reject {
        claim: CommandClaim,
        now: String,
        code: CommandFailureCode,
    },
}

#[async_trait::async_trait]
impl AgentCommandWorkerStore for MongoSandboxStore {
    async fn command_reconcile_heads(
        &self,
        agent_ids: &[layer2_core::AgentId],
    ) -> Result<Vec<layer2_core::sandbox::agent_io::CommandReconcileHead>, CommandLedgerError> {
        super::reconcile_heads::read(self, agent_ids).await
    }

    async fn reject_unclaimed_command(
        &self,
        id: &layer2_core::ids::AgentCommandId,
        expected_revision: u64,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        use layer2_core::sandbox::agent_io::AgentCommandStore;
        let command = self
            .get_command(id)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        super::unclaimed::run(self, &command, expected_revision, code, now).await
    }

    async fn command_work_page(
        &self,
        page: &layer2_core::sandbox::store::PageRequest,
    ) -> Result<layer2_core::sandbox::store::Page<AdmittedAgentCommand>, CommandLedgerError> {
        use futures_util::TryStreamExt;
        use mongodb::bson::doc;
        layer2_core::sandbox::store::PageRequest::new(page.limit, page.cursor.clone())
            .map_err(|_| CommandLedgerError::Invalid)?;
        let mut filter = doc! {
            "status": super::records::work_scan_status_filter(),
            "_id": { "$type": "string" },
            "$expr": { "$not": [super::reconcile_park::blocks_discovery()] },
        };
        if self
            .empty_discovery
            .empty(
                super::super::empty_discovery::Kind::Commands,
                &self.agent_commands,
                filter.clone(),
            )
            .await
        {
            return Ok(layer2_core::sandbox::store::Page {
                items: Vec::new(),
                next: None,
            });
        }
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$type": "string", "$gt": cursor });
        }
        let mut cursor = self
            .agent_commands
            .find(filter)
            .sort(doc! { "_id": 1 })
            .hint(mongodb::options::Hint::Name(
                "agent_command_work_scan".into(),
            ))
            .limit(i64::from(page.limit) + 1)
            .max_time(std::time::Duration::from_secs(10))
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let mut items = Vec::new();
        let mut examined = 0;
        let mut last = page.cursor.clone();
        let mut next = None;
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            if examined == page.limit {
                next = last;
                break;
            }
            examined += 1;
            let id = document
                .get_str("_id")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            last = Some(id.to_owned());
            match super::records::read(&document) {
                Ok(command)
                    if super::reconcile_park::stop_response_recheck(&document).is_none()
                        || super::targeted_control::validate_retained_cancel(
                            &document, &command,
                        )
                        .is_ok() =>
                {
                    items.push(command)
                }
                Ok(_) | Err(CommandLedgerError::Corrupt) => {
                    super::reconcile_park::malformed(self, &document).await?
                }
                Err(error) => return Err(error),
            }
        }
        self.empty_discovery
            .observed(super::super::empty_discovery::Kind::Commands, examined == 0);
        let mut result = layer2_core::sandbox::agent_io::finish_command_work_page(items, page)?;
        result.next = next;
        Ok(result)
    }

    async fn reconcile_command(
        &self,
        id: &layer2_core::ids::AgentCommandId,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        let ((command, outcome), transaction_attempt) =
            transaction_observed(self, Change::Reconcile(id.clone())).await?;
        if let Some(outcome) = outcome {
            outcome.record();
            match (outcome, command.as_ref()) {
                (Outcome::Settled, Some(command)) => {
                    command_reconcile::settled(
                        id,
                        transaction_attempt,
                        command.status,
                        SettlementConfirmation::CommitAcknowledged,
                    );
                }
                (Outcome::Blocked(block), command) => block.log(
                    id.as_str(),
                    command.map(|row| row.receipt.envelope.agent_id.as_str()),
                ),
                _ => {}
            }
        }
        command.ok_or(CommandLedgerError::NotFound)
    }

    async fn claim_next_command(
        &self,
        request: CommandClaimRequest,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        request.validate()?;
        transaction(
            self,
            Change::Claim {
                request,
                observed: None,
            },
        )
        .await
    }

    async fn claim_observed_command(
        &self,
        request: CommandClaimRequest,
        command_id: &layer2_core::ids::AgentCommandId,
        expected_revision: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        request.validate()?;
        transaction(
            self,
            Change::Claim {
                request,
                observed: Some((command_id.clone(), expected_revision)),
            },
        )
        .await
    }

    async fn renew_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
        expires_at: String,
    ) -> Result<(), CommandLedgerError> {
        CommandClaimRequest {
            agent_id: claim.agent_id.clone(),
            holder: claim.holder.clone(),
            now: now.clone(),
            expires_at: expires_at.clone(),
        }
        .validate()?;
        transaction(
            self,
            Change::Renew {
                claim: claim.clone(),
                now,
                expires_at,
            },
        )
        .await
        .map(|_| ())
    }

    async fn release_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        transaction(
            self,
            Change::Release {
                claim: claim.clone(),
                now,
            },
        )
        .await
        .map(|_| ())
    }

    async fn reject_command(
        &self,
        claim: &CommandClaim,
        code: CommandFailureCode,
        now: String,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        transaction(
            self,
            Change::Reject {
                claim: claim.clone(),
                code,
                now,
            },
        )
        .await?
        .ok_or(CommandLedgerError::StaleClaim)
    }
}

async fn transaction(
    store: &MongoSandboxStore,
    change: Change,
) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
    transaction_observed(store, change)
        .await
        .map(|((command, _), _)| command)
}

pub(in crate::store) type TransactionResult = (Option<AdmittedAgentCommand>, Option<Outcome>);

async fn transaction_observed(
    store: &MongoSandboxStore,
    change: Change,
) -> Result<(TransactionResult, usize), CommandLedgerError> {
    enum Step {
        Committed(TransactionResult),
        Retry {
            yield_now: bool,
        },
        Unknown(
            TransactionResult,
            Option<terminal::Receipt>,
            Option<mongodb::bson::Timestamp>,
        ),
    }

    let reconciling = matches!(&change, Change::Reconcile(_));
    let member = store.admitted_current_owner_member();
    // Lease changes fence the sandbox, command and Agent lane. Only terminal
    // projection can also write the member, which needs its shared permit.
    let lease_only = matches!(
        &change,
        Change::Claim { .. } | Change::Renew { .. } | Change::Release { .. }
    );
    for attempt in 1..=TRANSACTION_ATTEMPTS {
        let (mut session, admission) = if lease_only && member.is_some() {
            let session = tokio::time::timeout_at(store_deadline(), store.client.start_session())
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let guard = AdmittedTransaction::with_permit(None, &session);
            (session, Some(guard))
        } else {
            store
                .open_admitted_session(member.as_deref(), store_deadline(), "command_worker")
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?
        };
        let step = run_admitted(admission, || async {
            let mut scope = TransactionScope::start(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            if reconciling {
                command_reconcile::transaction_started(attempt);
            }
            let applied = Box::pin(command_worker::worker(store, &change, &mut scope)).await;
            let session = scope.release();
            let (result, receipt) = match applied {
                Ok(result) => result,
                Err(ApplyError::Domain(CommandLedgerError::Conflict)) if reconciling => {
                    let _ = session.abort_guarded().await;
                    return Ok(Step::Retry { yield_now: true });
                }
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    if is_transient(&error) {
                        return Ok(Step::Retry { yield_now: true });
                    }
                    return Err(CommandLedgerError::Unavailable);
                }
            };
            match commit_transaction(session).await {
                CommitOutcome::Committed => Ok(Step::Committed(result)),
                CommitOutcome::Retry(_) => Ok(Step::Retry { yield_now: false }),
                CommitOutcome::Unknown(_) => {
                    Ok(Step::Unknown(result, receipt, session.operation_time()))
                }
                CommitOutcome::Failed(_) => Err(CommandLedgerError::Unavailable),
            }
        })
        .await?;
        match step {
            Step::Committed(result) => return Ok((result, attempt)),
            Step::Retry { yield_now } => {
                if yield_now {
                    tokio::task::yield_now().await;
                }
            }
            Step::Unknown(result, receipt, op_time) => {
                if let (Some(command), Some(Outcome::Blocked(block))) = &result {
                    if super::reconcile_park::confirmed(
                        store,
                        command.receipt.envelope.command_id.as_str(),
                        *block,
                        op_time,
                    )
                    .await?
                    {
                        return Ok((result, attempt));
                    }
                    return Err(CommandLedgerError::Unavailable);
                }
                if terminal::reconcile(store, receipt.as_ref(), op_time).await? {
                    return Ok((result, attempt));
                }
                if let (Some(command), Some(Outcome::Settled)) = &result {
                    Box::pin(super::reconcile_readback::observe(
                        store, command, attempt, op_time,
                    ))
                    .await;
                }
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(CommandLedgerError::Conflict)
}
