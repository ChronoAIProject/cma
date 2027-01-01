use crate::store::agent_ownership::admission::{store_deadline, MemberPermit};
use crate::store::agent_ownership::owner_from;
use crate::store::transaction_terminal::{
    run_admitted, with_member_permit, AdmittedTransaction, GuardedTerminal as _,
};
use layer2_core::agent_ownership::ReconciliationOwner;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandWorkerStore, CommandClaim, CommandClaimRequest,
    CommandFailureCode, CommandLedgerError,
};
use layer2_core::sandbox::store::{Page, PageRequest};
use mongodb::{bson::Document, ClientSession};

use super::super::sandbox_mongo::{
    commit_transaction, is_transient, CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use super::ApplyError;
use crate::store::agent_log_segments::{
    command_worker, terminal, transaction_scope::TransactionScope,
};
use cma_core_store::agent_commands::reconcile_telemetry::{self, Outcome, SettlementConfirmation};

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

fn observed_owner(
    document: &mongodb::bson::Document,
    command: &AdmittedAgentCommand,
) -> Option<ReconciliationOwner> {
    let [row] = document.get_array("scan_owner").ok()?.as_slice() else {
        return None;
    };
    let lease = owner_from(row.as_document()?).ok()?;
    let now = document.get_datetime("scan_time").ok()?.timestamp_millis();
    if lease.token.agent_id != command.receipt.envelope.agent_id || lease.expires_at_ms <= now {
        return None;
    }
    Some(ReconciliationOwner {
        token: lease.token,
        remaining_ms: u64::try_from(lease.expires_at_ms.checked_sub(now)?).ok()?,
    })
}

async fn record_malformed_park(
    store: &MongoSandboxStore,
    row: &Document,
) -> Result<(), CommandLedgerError> {
    use cma_core_store::agent_commands::reconciliation_park::MalformedDisposition;

    match store
        .core()
        .record_malformed_reconciliation(row, super::reconcile_park::SOURCE)
        .await?
    {
        MalformedDisposition::UnsupportedSchema => Outcome::UnsupportedEnvelope.record(),
        MalformedDisposition::Unchanged => {}
        MalformedDisposition::Recorded(block) => {
            Outcome::Blocked(block).record();
            block.log(row.get_str("_id").unwrap_or_default(), None);
        }
    }
    Ok(())
}

#[async_trait::async_trait]
impl AgentCommandWorkerStore for MongoSandboxStore {
    async fn command_reconcile_heads(
        &self,
        agent_ids: &[layer2_core::AgentId],
    ) -> Result<Vec<layer2_core::sandbox::agent_io::CommandReconcileHead>, CommandLedgerError> {
        self.core().read_command_reconcile_heads(agent_ids).await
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
        refuse_unclaimed(self, &command, expected_revision, code, now).await
    }

    async fn command_work_page(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(self.command_work_page_with_owners(page).await?.0)
    }

    async fn command_work_page_with_owners(
        &self,
        page: &PageRequest,
    ) -> Result<(Page<AdmittedAgentCommand>, Option<Vec<ReconciliationOwner>>), CommandLedgerError>
    {
        use futures_util::TryStreamExt;
        use mongodb::bson::doc;
        PageRequest::new(page.limit, page.cursor.clone())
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
            return Ok((
                Page {
                    items: Vec::new(),
                    next: None,
                },
                None,
            ));
        }
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$type": "string", "$gt": cursor });
        }
        let limit = i64::from(page.limit) + 1;
        let hint = mongodb::options::Hint::Name("agent_command_work_scan".into());
        let bound = std::time::Duration::from_secs(10);
        // Only join the scanned page. The owner observation never grants
        // execution and cannot hide a row or change the ledger cursor.
        let joined = if self.agent_ownership.is_some() {
            let owner_lookup = cma_operation_runner::owner_observation::COMMAND_SCAN_OWNER_LOOKUP
                .into_iter()
                .map(|(key, value)| (key.to_owned(), mongodb::bson::Bson::from(value)))
                .collect::<mongodb::bson::Document>();
            self.agent_commands
                .aggregate([
                    doc! {"$match": filter.clone()},
                    doc! {"$sort": {"_id": 1}},
                    doc! {"$limit": limit},
                    // Malformed-row disposition compares the exact stored BSON.
                    doc! {"$project": {"_id": 0, "command": "$$ROOT", "scan_time": "$$NOW"}},
                    doc! {"$lookup": owner_lookup},
                ])
                .hint(hint.clone())
                .max_time(bound)
                .await
                .ok()
        } else {
            None
        };
        let mut owners = joined.as_ref().map(|_| Vec::new());
        let mut cursor = match joined {
            Some(cursor) => cursor,
            None => self
                .agent_commands
                .find(filter)
                .sort(doc! { "_id": 1 })
                .hint(hint)
                .limit(limit)
                .max_time(bound)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?,
        };
        let mut items = Vec::new();
        let mut examined = 0;
        let mut last = page.cursor.clone();
        let mut next = None;
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            if examined == page.limit {
                next = last;
                break;
            }
            examined += 1;
            let document = if owners.is_some() {
                row.get_document("command")
                    .map_err(|_| CommandLedgerError::Corrupt)?
            } else {
                &row
            };
            let id = document
                .get_str("_id")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            last = Some(id.to_owned());
            match super::records::read(document) {
                Ok(command)
                    if super::reconcile_park::stop_response_recheck(document).is_none()
                        || super::targeted_control::validate_retained_cancel(
                            document, &command,
                        )
                        .is_ok() =>
                {
                    if let Some(owners) = &mut owners {
                        if let Some(owner) = observed_owner(&row, &command) {
                            owners.push(owner);
                        }
                    }
                    items.push(command)
                }
                Ok(_) | Err(CommandLedgerError::Corrupt) => {
                    record_malformed_park(self, document).await?
                }
                Err(error) => return Err(error),
            }
        }
        self.empty_discovery
            .observed(super::super::empty_discovery::Kind::Commands, examined == 0);
        let mut result = layer2_core::sandbox::agent_io::finish_command_work_page(items, page)?;
        result.next = next;
        Ok((result, owners))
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

    async fn recover_ended_interrupt(
        &self,
        agent: &layer2_core::sandbox::Agent,
    ) -> Result<bool, CommandLedgerError> {
        use layer2_core::sandbox::store::{
            AgentConversationMutation, AgentConversationStore, SandboxStoreError,
        };
        if self.agent_ownership.is_none() {
            return Ok(false);
        }
        let Some(mutation) =
            AgentConversationMutation::ended_interrupt(agent, layer2_core::now_rfc3339())
        else {
            return Ok(false);
        };
        match self.commit_agent_conversation(mutation).await {
            Ok(_) => Ok(true),
            Err(SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict) => Ok(false),
            Err(err) => Err(super::reconcile::domain_error(err)),
        }
    }

    async fn interrupt_lane(
        &self,
        agent: &layer2_core::AgentId,
    ) -> Result<Option<layer2_core::sandbox::agent_io::CommandLane>, CommandLedgerError> {
        let lane = self
            .agent_command_orders
            .find_one(mongodb::bson::doc! { "_id": agent.as_str() })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .ok_or(CommandLedgerError::StaleClaim)?;
        super::lane_records::read(&lane, agent.as_str()).map(Some)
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
            let session = crate::store::transaction_terminal::GuardedSession::from(session);
            let guard = AdmittedTransaction::with_permit(None::<MemberPermit>, &session);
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
                    if store
                        .core()
                        .confirmed_reconciliation_block(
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
                    Box::pin(
                        store
                            .core()
                            .observe_command_settlement(command, attempt, op_time),
                    )
                    .await;
                }
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(CommandLedgerError::Conflict)
}

async fn refuse_unclaimed(
    store: &MongoSandboxStore,
    expected: &AdmittedAgentCommand,
    revision: u64,
    code: CommandFailureCode,
    now: String,
) -> Result<(), CommandLedgerError> {
    enum Step {
        Committed,
        Retry,
        Unknown(Option<terminal::Receipt>, Option<mongodb::bson::Timestamp>),
    }

    let member = store.admitted_owner_member(&expected.receipt.envelope.agent_id);
    for _ in 0..TRANSACTION_ATTEMPTS {
        let (mut session, admission) = store
            .open_admitted_session(member.as_deref(), store_deadline(), "command_refuse")
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let step = with_member_permit(admission, async {
            let mut scope = TransactionScope::start(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let result = Box::pin(command_worker::refuse(
                store,
                expected,
                revision,
                code,
                now.clone(),
                &mut scope,
            ))
            .await;
            let session = scope.release();
            let receipt = match result {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    if is_transient(&error) {
                        return Ok(Step::Retry);
                    }
                    return Err(CommandLedgerError::Unavailable);
                }
            };
            match commit_transaction(session).await {
                CommitOutcome::Committed => Ok(Step::Committed),
                CommitOutcome::Retry(_) => Ok(Step::Retry),
                CommitOutcome::Unknown(_) => Ok(Step::Unknown(receipt, session.operation_time())),
                CommitOutcome::Failed(_) => Err(CommandLedgerError::Unavailable),
            }
        })
        .await?;
        match step {
            Step::Committed => return Ok(()),
            Step::Retry => continue,
            Step::Unknown(receipt, op_time) => {
                if terminal::reconcile(store, receipt.as_ref(), op_time).await? {
                    return Ok(());
                }
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(CommandLedgerError::Conflict)
}

/// Fence the present parent of this Agent in the refusing transaction.
pub(in crate::store) async fn fence_refused_parent(
    store: &MongoSandboxStore,
    agent: &layer2_core::AgentId,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let core = store.core();
    let agent = core
        .load_command_agent(super::super::agents::REPAIRS, agent, session)
        .await?;
    core.fence_command_parent(agent.as_ref(), session).await
}

/// Release the unused budget reservation of a refused command, with the error
/// that the command ledger reports for it.
pub(in crate::store) async fn release_refused_reserve(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    Ok(super::super::budget::release_unexecuted(store, command, session).await?)
}
