//! Durable command/response reservation in an additive ledger. No runtime input
//! is issued here; unknown commits are recovered by the same idempotency key.

use super::sandbox_mongo::MongoSandboxStore;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AdmittedQueuedInterrupt, AgentCommandStore, CommandLedgerError,
    CommandReservation, CommandReservationResult, QueuedInterruptReservation,
};

pub(super) mod audit;
/// The settlement of many retired Agents lives in Core Store. Here are its
/// steps over the budget and the write batch of this crate, and the forwards.
pub(in crate::store) mod batch_settle {
    use cma_core_store::agent_commands::batch_settlement::{
        BatchSettlementEffects, InterruptionBatch, PrefetchedSettlement,
    };
    pub(in crate::store) use cma_core_store::agent_commands::batch_settlement::{
        PlannedBudgetSettlements, RetiredAgentSettlement,
    };
    use layer2_core::sandbox::Agent;
    use mongodb::{bson::Document, ClientSession, Namespace};

    use super::{ApplyError, MongoSandboxStore};
    use crate::store::{
        budget,
        native_retirement_action::bulk_batch::{RetirementWriteBatch, WriteCheck, WriteErrorClass},
        sandbox_transactions::atomic_retire::retire_prefetch::PrefetchedCommandSettlement,
    };

    impl BatchSettlementEffects for MongoSandboxStore {
        fn turn_budget_key(&self, agent: &Agent, turn: u64) -> String {
            budget::turn_key(agent, turn)
        }
    }

    impl InterruptionBatch for RetirementWriteBatch {
        fn update_one(&mut self, rows: Namespace, filter: Document, update: Document) {
            self.push_update_one(
                rows,
                filter,
                update,
                false,
                WriteCheck::MatchedOneCommand,
                WriteErrorClass::Default,
            );
        }
    }

    /// Plan the interruption of the unfinished commands and lanes of these
    /// retired Agents onto `batch`. Rows that were read before are not read again.
    pub(in crate::store) async fn plan_retired_agents_batch(
        store: &MongoSandboxStore,
        tx: &mut ClientSession,
        agents: &[RetiredAgentSettlement<'_>],
        at: &str,
        prefetched: Option<PrefetchedCommandSettlement>,
        batch: &mut RetirementWriteBatch,
    ) -> Result<PlannedBudgetSettlements, ApplyError> {
        let prefetched = prefetched.map(|read| PrefetchedSettlement {
            unfinished_commands: read.unfinished_commands,
            command_orders: read.command_orders,
            model_budgets: read.model_budgets,
        });
        store
            .core()
            .plan_retired_settlements(store, agents, at, prefetched, batch, tx)
            .await
    }

    /// Settle the budgets that the batch ends, after its writes were sent.
    pub(in crate::store) async fn finish_budget_settlements(
        store: &MongoSandboxStore,
        tx: &mut ClientSession,
        agents: &[RetiredAgentSettlement<'_>],
        at: &str,
        planned: PlannedBudgetSettlements,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .finish_retired_settlements(store, agents, at, planned, tx)
            .await
    }
}
pub(super) mod binding;
mod indexes;
#[cfg(test)]
mod lane_record_tests;
/// The withdrawal and the edit of a queued message live in Core Store. Here are
/// the steps whose owners are still in this crate, and the forwards for the
/// callers that hold an open worker or revive transaction.
pub(in crate::store) mod queued_cancellation {
    use cma_core_store::agent_commands::{
        queued_cancellation::QueuedInputEffects, queued_withdrawal::WithdrawalEffects,
    };
    use layer2_core::{
        resource_access::ResourcePolicyRecord,
        sandbox::{
            agent_io::{
                CommandLedgerError, QueuedCancellationOutcome, QueuedCancellationReservation,
            },
            binding::BindingConversationAuthority,
            Agent, Sandbox,
        },
    };
    use mongodb::{bson::Document, ClientSession};

    use super::{ApplyError, MongoSandboxStore};
    use crate::store::{
        agent_log_segments::{command_worker, terminal, transaction_scope::TransactionScope},
        bindings, cancel_output_revisions, resource_access, sandboxes,
    };

    pub(in crate::store) mod apply {
        use layer2_core::sandbox::agent_io::{
            AdmittedAgentCommand, QueuedCancellationOutcome, QueuedCancellationReservation,
        };
        use mongodb::ClientSession;

        use super::super::{ApplyError, MongoSandboxStore};

        pub(in crate::store) async fn apply(
            store: &MongoSandboxStore,
            request: &QueuedCancellationReservation,
            session: &mut ClientSession,
        ) -> Result<QueuedCancellationOutcome, ApplyError> {
            store
                .core()
                .cancel_queued_response_in_session(store, request, session)
                .await
        }

        pub(in crate::store::agent_commands) async fn validate_revive_cancellation(
            store: &MongoSandboxStore,
            response: &AdmittedAgentCommand,
            session: &mut ClientSession,
        ) -> Result<(), ApplyError> {
            store
                .core()
                .require_withdrawal_receipt_in_session(response, session)
                .await
        }
    }

    impl WithdrawalEffects for MongoSandboxStore {
        async fn withdraw(
            &self,
            request: &QueuedCancellationReservation,
            scope: &mut TransactionScope<'_>,
        ) -> Result<(QueuedCancellationOutcome, Option<terminal::Receipt>), ApplyError> {
            command_worker::cancel(self, request, scope).await
        }
    }

    impl QueuedInputEffects for MongoSandboxStore {
        async fn conversation_authority(
            &self,
            proof: Option<&BindingConversationAuthority>,
            session: &mut ClientSession,
        ) -> Result<(), ApplyError> {
            self.bindings
                .conversation_authority(proof, session)
                .await
                .map_err(bindings::command_fence_error)
        }

        fn policy_collection(&self) -> &str {
            self.resource_policies.name()
        }

        fn read_sandbox(&self, row: &Document) -> Result<Sandbox, CommandLedgerError> {
            sandboxes::read_sandbox(row).map_err(|_| CommandLedgerError::Corrupt)
        }

        fn read_policy(&self, row: &Document) -> Result<ResourcePolicyRecord, CommandLedgerError> {
            resource_access::read_inventory_policy(row).map_err(|_| CommandLedgerError::Corrupt)
        }

        fn withdrawal_update(
            &self,
            row: &Document,
            agent: &Agent,
            replay: bool,
        ) -> Option<Document> {
            cancel_output_revisions::withdrawal_update(row, agent, replay)
        }
    }
}
/// Core Store folds the log of a sent command into its ledger. This is its
/// implementation over the application's ownership and binding owners, with
/// forwards for the callers that hold an open transaction.
pub(in crate::store) mod reconcile {
    use super::{audit, reconcile_park, targeted_control, ApplyError, MongoSandboxStore};
    use crate::store::{
        agent_conversation_store::ConversationReceipt, agent_ownership::FenceError, bindings,
    };
    pub(super) use cma_core_store::agent_commands::reconciliation::store_refusal as domain_error;
    use cma_core_store::agent_commands::{
        ended_interrupt::{self, Collections, EndedInterruptEffects},
        legacy_evidence::EvidenceError,
        reconciliation::{command_evidence, ReconciliationEffects},
    };
    use layer2_core::{
        ids::AgentId,
        sandbox::{
            agent_io::{
                AdmittedAgentCommand, AgentCommandEnvelope, CommandAuthorizationAudit,
                CommandEvidence, CommandLedgerError, TargetedControlBinding,
            },
            binding::BindingConversationAuthority,
            store::AgentConversationMutation,
            Agent, AgentLogEntry,
        },
    };
    use mongodb::{bson::Document, ClientSession};

    impl ReconciliationEffects for MongoSandboxStore {
        fn build_source(&self) -> &str {
            reconcile_park::SOURCE
        }

        fn agents_are_owned(&self) -> bool {
            self.agent_ownership.is_some()
        }

        async fn continuation_retry_proof(
            &self,
            envelope: &AgentCommandEnvelope,
            session: &mut ClientSession,
        ) -> Result<Option<BindingConversationAuthority>, ApplyError> {
            self.bindings
                .continuation_retry_proof(envelope, session)
                .await
                .map_err(bindings::command_fence_error)
        }

        async fn fence_agent_owner(
            &self,
            agent: &AgentId,
            session: &mut ClientSession,
        ) -> Result<(), ApplyError> {
            self.fence_agent_effect_transaction(agent, session)
                .await
                .map_err(|error| match error {
                    FenceError::Driver(error) => ApplyError::Driver(error),
                    FenceError::Domain(error) => ApplyError::Domain(domain_error(error)),
                })
        }
    }

    impl EndedInterruptEffects for MongoSandboxStore {
        fn read_audit(
            &self,
            row: &Document,
        ) -> Result<CommandAuthorizationAudit, CommandLedgerError> {
            audit::read(row)
        }

        async fn evidence(
            &self,
            agent: &Agent,
            row: &Document,
            command: &AdmittedAgentCommand,
            session: &mut ClientSession,
        ) -> Result<CommandEvidence, ApplyError> {
            command_evidence(self, (agent, row), command, None, session)
                .await
                .map(|(evidence, _)| evidence)
                .map_err(|error| match error {
                    EvidenceError::Apply(error) => error,
                    _ => CommandLedgerError::Corrupt.into(),
                })
        }

        async fn checked_cancel(
            &self,
            row: &Document,
            command: &AdmittedAgentCommand,
            session: &mut ClientSession,
        ) -> Result<Option<TargetedControlBinding>, ApplyError> {
            Ok(self
                .core()
                .checked_cancel(self, row, command, Some(session))
                .await?
                .map(|(binding, _)| binding))
        }

        fn retained_target(
            &self,
            row: &Document,
        ) -> Result<Option<TargetedControlBinding>, CommandLedgerError> {
            targeted_control::binding(row)
        }
    }

    #[cfg(test)]
    pub(in crate::store) async fn apply(
        store: &MongoSandboxStore,
        id: &layer2_core::ids::AgentCommandId,
        session: &mut ClientSession,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        store
            .core()
            .reconcile_command(store, id, session)
            .await
            .map(|(command, _)| command)
    }

    /// Fold the existing command ledger against the terminal event just published in this transaction.
    pub(in crate::store) async fn settle_interrupted_first_message(
        store: &MongoSandboxStore,
        current: &Agent,
        logs: &[AgentLogEntry],
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .settle_interrupted_first_message(store, current, logs, session)
            .await
    }

    /// Read the command that started this turn on the original publication session.
    pub(in crate::store) async fn settle_published_response(
        store: &MongoSandboxStore,
        previous: &Agent,
        turn: u64,
        publication: &ConversationReceipt,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .settle_published_response(store, previous, turn, publication, session)
            .await
    }

    /// Retire the exact expired Stop on the conversation writer's session.
    pub(super) async fn retire_ended_interrupt(
        store: &MongoSandboxStore,
        agent: &Agent,
        latest_turn: Option<u64>,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        ended_interrupt::retire(
            store.core(),
            Collections {
                commands: &store.agent_commands,
                audits: &store.command_authorization_audits,
                agents: &store.agents,
                lanes: &store.agent_command_orders,
            },
            store,
            store.agent_ownership.is_some(),
            agent,
            latest_turn,
            mutation,
            session,
        )
        .await
    }
}
pub(super) mod reconcile_park {
    pub(crate) mod recovery;
    #[cfg(test)]
    pub(in crate::store) use recovery::{
        assert_stale_predecessor_park_is_fenced, publish_fixture_review_park,
    };

    pub(super) use cma_core_store::agent_commands::reconciliation_filter::blocks_discovery;
    #[cfg(test)]
    pub(crate) use cma_core_store::agent_commands::reconciliation_filter::Reason;
    pub(super) use cma_core_store::agent_commands::reconciliation_park::stop_response_recheck;
    #[cfg(test)]
    use {
        super::{ApplyError, MongoSandboxStore},
        cma_core_store::agent_commands::reconciliation_park::Block,
        mongodb::{bson::Document, ClientSession},
    };

    pub(super) const SOURCE: &str = match option_env!("CHRONO_BUILD_SHA") {
        Some(source) => source,
        None => "development",
    };

    #[cfg(test)]
    pub(super) async fn block(
        store: &MongoSandboxStore,
        command: &Document,
        reason: Reason,
        agent: Option<&Document>,
        lane: Option<&Document>,
        session: &mut ClientSession,
    ) -> Result<Block, ApplyError> {
        store
            .core()
            .record_reconciliation_block_in_session(command, reason, agent, lane, SOURCE, session)
            .await
    }
}
/// Core Store owns the command records and their settlement. This is its
/// implementation over the application's lifecycle and budget owners, with
/// forwards for the callers that hold a lifecycle transaction.
pub(in crate::store) mod records {
    use super::{ApplyError, MongoSandboxStore};
    use crate::store::{budget, stale_turns};
    use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck, GuardedWriteError};
    use cma_core_store::agent_commands::unfinished_settlement::CommandSettlementEffects;
    pub(in crate::store) use cma_core_store::agent_commands::{
        records::{
            document, integer, read, set_status, work_scan_status_filter, ADMITTED, INTERRUPTED,
            PENDING_STARTUP, UNFINISHED,
        },
        unfinished_settlement::{CommandCutoff, CommandSettlementCounts, CommandSettlementTarget},
    };
    use layer2_core::{
        ids::AgentId,
        sandbox::{
            agent_io::{AdmittedAgentCommand, CommandLedgerError},
            Agent,
        },
    };
    use mongodb::{
        bson::{doc, Document},
        ClientSession,
    };

    pub(super) fn guard_error(error: GuardedWriteError) -> ApplyError {
        match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
        }
    }

    impl CommandSettlementEffects for MongoSandboxStore {
        async fn holds_agent_fence(
            &self,
            agent: &AgentId,
            fence: u64,
            session: &mut ClientSession,
        ) -> Result<bool, ApplyError> {
            check_fence(&self.agents, session, agent.as_str(), fence)
                .await
                .map(|fence| fence == FenceCheck::Current)
                .map_err(guard_error)
        }

        async fn turn_budget_row(
            &self,
            agent: &Agent,
            turn: u64,
            session: &mut ClientSession,
        ) -> Result<Option<Document>, ApplyError> {
            Ok(stale_turns::find_with_proof_budget(
                &self.model_budget,
                doc! {"_id": budget::turn_key(agent, turn)},
                session,
                false,
            )
            .await?)
        }

        async fn budget_row(
            &self,
            key: &str,
            session: &mut ClientSession,
        ) -> Result<Option<Document>, ApplyError> {
            Ok(self
                .model_budget
                .find_one(doc! {"_id": key})
                .session(session)
                .await?)
        }

        async fn release_ended_budget(
            &self,
            command: &AdmittedAgentCommand,
            session: &mut ClientSession,
        ) -> Result<(), ApplyError> {
            Ok(budget::release_unexecuted(self, command, session).await?)
        }

        async fn settle_bound_interruption(
            &self,
            agent: &Agent,
            pending: &[AdmittedAgentCommand],
            session: &mut ClientSession,
        ) -> Result<(), ApplyError> {
            self.core()
                .settle_bound_first_message(self, agent, pending, session)
                .await
        }

        async fn settle_ended_turn(
            &self,
            agent: &Agent,
            at: &str,
            session: &mut ClientSession,
        ) -> Result<(), ApplyError> {
            Ok(budget::settle_owner_stop(self, agent, at, session).await?)
        }
    }

    pub struct Interrupted;

    impl MongoSandboxStore {
        /// Settle this Agent's outstanding commands in the caller's transaction.
        /// The caller owns the lifecycle and output writes and commits the session.
        pub async fn settle_unfinished(
            &self,
            tx: &mut ClientSession,
            target: CommandSettlementTarget<'_>,
            cutoff: CommandCutoff<'_>,
            outcome: Interrupted,
        ) -> Result<u64, ApplyError> {
            Ok(self
                .settle_unfinished_by_status(tx, target, cutoff, outcome)
                .await?
                .total())
        }

        /// Report the prior status of each command staged for interruption.
        /// The caller must confirm the transaction before publishing the counts.
        pub async fn settle_unfinished_by_status(
            &self,
            tx: &mut ClientSession,
            target: CommandSettlementTarget<'_>,
            cutoff: CommandCutoff<'_>,
            _: Interrupted,
        ) -> Result<CommandSettlementCounts, ApplyError> {
            self.core()
                .settle_unfinished_commands(self, target, cutoff, tx)
                .await
        }
    }
}
pub(in crate::store) mod reserve;
mod retry;
#[cfg(test)]
mod retry_tests;
/// Forwards for the lifecycle transactions that publish or roll back a startup.
mod startup {
    use super::{ApplyError, MongoSandboxStore};
    pub(super) use cma_core_store::agent_commands::startup::startup_identity;
    use layer2_core::{
        ids::{AgentCommandId, AgentId},
        sandbox::agent_io::{AdmissionReceipt, CommandFailure},
    };
    use mongodb::{bson::Document, ClientSession};

    pub(super) async fn verify_startup_replay(
        store: &MongoSandboxStore,
        agent_id: &AgentId,
        command: &Document,
        tx: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .require_startup_replay(agent_id, command, tx)
            .await
    }

    impl MongoSandboxStore {
        pub(crate) async fn startup_failure_matches(
            &self,
            tx: &mut ClientSession,
            startup: &Document,
            agent_fence: u64,
            receipt: &AdmissionReceipt,
            hold: Option<&str>,
            failure: &CommandFailure,
        ) -> Result<bool, ApplyError> {
            self.core()
                .startup_failure_is_stored(self, startup, agent_fence, (receipt, hold), failure, tx)
                .await
        }

        pub async fn settle_startup_failure(
            &self,
            tx: &mut ClientSession,
            agent_fence: u64,
            receipt: &AdmissionReceipt,
            hold: Option<&str>,
            failure: &CommandFailure,
        ) -> Result<(), ApplyError> {
            self.core()
                .fail_startup_prompt(self, agent_fence, (receipt, hold), failure, tx)
                .await
        }

        pub async fn release_startup(
            &self,
            tx: &mut ClientSession,
            agent_id: &AgentId,
            command_id: &AgentCommandId,
            agent_fence: u64,
        ) -> Result<(), ApplyError> {
            self.core()
                .release_startup_prompt(self, agent_id, command_id, agent_fence, tx)
                .await
        }
    }
}
#[cfg(test)]
mod startup_tests;
/// The control of a running message lives in Core Store. Here are the steps
/// whose owners are still in this crate, and the forwards for its callers.
pub(in crate::store) mod targeted_control {
    use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
    use cma_core_store::agent_commands::{
        interrupting_message::InterruptingMessageEffects,
        targeted_control::{ControlAttempts, ControlEffects, ControlReservation},
        turn_cancel::TurnCancelEffects,
    };
    use layer2_core::{
        ids::{AgentId, SandboxId},
        sandbox::{
            agent_io::{
                AdmittedAgentCommand, CommandLedgerError, CommandReservation,
                CommandReservationResult, TargetedControlReservation,
            },
            lifecycle::ActiveOpLease,
            Agent, AgentLogEntry,
        },
    };
    use mongodb::{bson::Document, ClientSession};
    use tokio::{sync::OwnedMutexGuard, time::Instant};

    use super::{records, reserve, retry::CommandAdmissionRetries, ApplyError, MongoSandboxStore};
    use crate::store::{
        agent_capacity_recovery::source::envelope_filter,
        agent_conversation_store::ConversationReceipt,
        agent_log_segments::{source_keys::CmaReadPort, StoreLogs},
        cancel_output_revisions,
    };

    #[cfg(test)]
    mod settlement_tests;
    #[cfg(test)]
    pub(in crate::store) use settlement_tests::TurnInterruptPublication;

    pub(in crate::store) use cma_core_store::agent_commands::turn_cancel::matches_requested_stop;
    pub(super) use cma_core_store::agent_commands::turn_cancel::{
        binding, validate_retained_cancel,
    };

    impl TurnCancelEffects for MongoSandboxStore {
        type Reads = CmaReadPort;

        fn agent_logs(&self) -> StoreLogs<'_> {
            self.logs()
        }

        async fn holds_sandbox_fence(
            &self,
            sandbox: &SandboxId,
            fence: u64,
            session: &mut ClientSession,
        ) -> Result<bool, ApplyError> {
            check_fence(&self.sandboxes, session, sandbox.as_str(), fence)
                .await
                .map(|fence| fence == FenceCheck::Current)
                .map_err(records::guard_error)
        }
    }

    /// The admission retries of this process, as Core Store drives them.
    pub struct Attempts(CommandAdmissionRetries);

    impl ControlAttempts for Attempts {
        async fn next(&mut self) -> bool {
            self.0.next().await
        }

        fn deadline(&self) -> Instant {
            self.0.deadline()
        }
    }

    impl ControlEffects for MongoSandboxStore {
        type Attempts = Attempts;
        /// Absent when this process does not coordinate its control writes.
        type Writer = Option<OwnedMutexGuard<()>>;

        fn control_attempts(&self, request: &TargetedControlReservation) -> Attempts {
            Attempts(CommandAdmissionRetries::with_deadline(
                request.command.authority_deadline,
                request.retry_deadline,
            ))
        }

        async fn control_writer(&self, agent: &AgentId, deadline: Instant) -> Option<Self::Writer> {
            if self.agent_control_write_coordination {
                self.agent_writes
                    .lock_until(agent, deadline)
                    .await
                    .map(Some)
            } else {
                Some(None)
            }
        }

        fn text_floor(&self, row: &Document, agent: &Agent, turn: u64) -> Option<u64> {
            cancel_output_revisions::floor(row, agent, turn)
        }

        fn presentation_floor(&self, row: &Document, agent: &Agent, turn: u64) -> Option<u64> {
            cancel_output_revisions::presentation_floor(row, agent, turn)
        }

        fn agent_fence_filter(
            &self,
            agent: &Agent,
            row: &Document,
        ) -> Result<Document, CommandLedgerError> {
            envelope_filter(agent, row).map_err(|_| CommandLedgerError::Corrupt)
        }

        async fn reserve_control(
            &self,
            command: &CommandReservation,
            control: ControlReservation<'_>,
            session: &mut ClientSession,
        ) -> Result<(CommandReservationResult, Option<Box<AdmittedAgentCommand>>), ApplyError>
        {
            let guard = reserve::ReservationGuard::Control {
                response_fence: control.response_fence,
                binding: control.binding,
                cancel: control.cancel,
                replacement: control.replacement,
                queued: control.queued,
            };
            reserve::apply_guarded(self, command, guard, session).await
        }
    }

    impl InterruptingMessageEffects for MongoSandboxStore {
        async fn reserve_message(
            &self,
            command: &CommandReservation,
            session: &mut ClientSession,
        ) -> Result<CommandReservationResult, ApplyError> {
            reserve::apply(self, command, session).await
        }
    }

    impl MongoSandboxStore {
        /// Settle the exact turn captured before Op 6, after its interruption and
        /// the Paused Agent have been staged in the caller's transaction.
        pub async fn settle_pause_turn(
            &self,
            tx: &mut ClientSession,
            pause: &ActiveOpLease,
            previous: &Agent,
            agent_fence: u64,
            cutoff: &AgentLogEntry,
        ) -> Result<(), ApplyError> {
            self.core()
                .settle_paused_turn(self, pause, (previous, agent_fence), cutoff, tx)
                .await
        }
    }

    /// Called only for a fresh recorder or sealed stop in its ownership-fenced transaction.
    pub(in crate::store) async fn settle_published_interrupt(
        store: &MongoSandboxStore,
        previous: &Agent,
        receipt: &ConversationReceipt,
        tx: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .settle_published_interrupt(store, previous, receipt, tx)
            .await
    }
}
/// The worker of the command ledger lives in Core Store. Here are the steps
/// whose owners are still in this crate, and the store contract over it.
pub(in crate::store) mod worker {
    use cma_core_store::{
        agent_commands::{
            command_worker::{CommandWorkerEffects, Refusal},
            member_transactions::{MemberTransactions, OpenedSession},
        },
        transaction_terminal::guarded::{AdmittedTransaction, GuardedSession},
    };
    use layer2_core::{
        agent_ownership::{OwnershipLease, ReconciliationOwner},
        ids::{AgentCommandId, AgentId},
        sandbox::{
            agent_io::{
                AdmittedAgentCommand, AgentCommandStore as _, AgentCommandWorkerStore,
                CommandClaim, CommandClaimRequest, CommandFailureCode, CommandLane,
                CommandLedgerError, CommandReconcileHead,
            },
            store::{
                AgentConversationMutation, AgentConversationStore as _, Page, PageRequest,
                SandboxStoreError,
            },
            Agent,
        },
    };
    use mongodb::{
        bson::{Document, Timestamp},
        ClientSession,
    };

    use super::{ApplyError, MongoSandboxStore};
    use crate::store::{
        agent_log_segments::{command_worker, terminal, transaction_scope::TransactionScope},
        agent_ownership::{
            admission::{store_deadline, MemberPermit},
            owner_from,
        },
        agents, budget,
        empty_discovery::Kind,
    };

    pub(in crate::store) use cma_core_store::agent_commands::command_worker::{
        Change, ChangeResult as TransactionResult,
    };

    impl MemberTransactions for MongoSandboxStore {
        fn owner_member(&self, agent: &AgentId) -> Option<String> {
            self.admitted_owner_member(agent)
        }

        async fn open_session(
            &self,
            member: Option<&str>,
            operation: &'static str,
        ) -> Result<OpenedSession, CommandLedgerError> {
            self.open_admitted_session(member, store_deadline(), operation)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)
        }

        async fn receipt_is_stored(
            &self,
            receipt: Option<&terminal::Receipt>,
            at: Option<Timestamp>,
        ) -> Result<bool, CommandLedgerError> {
            terminal::reconcile(self, receipt, at).await
        }
    }

    impl CommandWorkerEffects for MongoSandboxStore {
        fn current_member(&self) -> Option<String> {
            self.admitted_current_owner_member()
        }

        async fn open_lease_session(&self) -> Result<OpenedSession, CommandLedgerError> {
            let session = tokio::time::timeout_at(store_deadline(), self.client.start_session())
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let session = GuardedSession::from(session);
            let guard = AdmittedTransaction::with_permit(None::<MemberPermit>, &session);
            Ok((session, Some(guard)))
        }

        async fn change_command(
            &self,
            change: &Change,
            scope: &mut TransactionScope<'_>,
        ) -> Result<(TransactionResult, Option<terminal::Receipt>), ApplyError> {
            command_worker::worker(self, change, scope).await
        }

        async fn refuse_command(
            &self,
            refusal: Refusal<'_>,
            scope: &mut TransactionScope<'_>,
        ) -> Result<Option<terminal::Receipt>, ApplyError> {
            let Refusal {
                expected,
                revision,
                code,
                now,
            } = refusal;
            command_worker::refuse(self, expected, revision, code, now.to_owned(), scope).await
        }

        async fn commit_conversation(
            &self,
            mutation: AgentConversationMutation,
        ) -> Result<(), SandboxStoreError> {
            self.commit_agent_conversation(mutation).await.map(|_| ())
        }

        async fn scan_is_empty(&self, pending: Document) -> bool {
            self.empty_discovery
                .empty(Kind::Commands, &self.agent_commands, pending)
                .await
        }

        fn observe_scan(&self, empty: bool) {
            self.empty_discovery.observed(Kind::Commands, empty);
        }

        fn read_owner_lease(&self, row: &Document) -> Option<OwnershipLease> {
            owner_from(row).ok()
        }
    }

    #[async_trait::async_trait]
    impl AgentCommandWorkerStore for MongoSandboxStore {
        async fn command_reconcile_heads(
            &self,
            agent_ids: &[AgentId],
        ) -> Result<Vec<CommandReconcileHead>, CommandLedgerError> {
            self.core().read_command_reconcile_heads(agent_ids).await
        }

        async fn reject_unclaimed_command(
            &self,
            id: &AgentCommandId,
            expected_revision: u64,
            code: CommandFailureCode,
            now: String,
        ) -> Result<(), CommandLedgerError> {
            let command = self
                .get_command(id)
                .await?
                .ok_or(CommandLedgerError::NotFound)?;
            let refusal = Refusal {
                expected: &command,
                revision: expected_revision,
                code,
                now: &now,
            };
            self.core().refuse_unclaimed_command(self, refusal).await
        }

        async fn command_work_page(
            &self,
            page: &PageRequest,
        ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
            Ok(self.core().command_work_page(self, page).await?.0)
        }

        async fn command_work_page_with_owners(
            &self,
            page: &PageRequest,
        ) -> Result<
            (Page<AdmittedAgentCommand>, Option<Vec<ReconciliationOwner>>),
            CommandLedgerError,
        > {
            self.core().command_work_page(self, page).await
        }

        async fn reconcile_command(
            &self,
            id: &AgentCommandId,
        ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
            self.core().reconcile_dispatched(self, id).await
        }

        async fn recover_ended_interrupt(&self, agent: &Agent) -> Result<bool, CommandLedgerError> {
            self.core().recover_ended_interrupt(self, agent).await
        }

        async fn interrupt_lane(
            &self,
            agent: &AgentId,
        ) -> Result<Option<CommandLane>, CommandLedgerError> {
            self.core().interrupt_lane(agent).await.map(Some)
        }

        async fn claim_next_command(
            &self,
            request: CommandClaimRequest,
        ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
            self.core().claim_command(self, request, None).await
        }

        async fn claim_observed_command(
            &self,
            request: CommandClaimRequest,
            command_id: &AgentCommandId,
            expected_revision: u64,
        ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
            let observed = Some((command_id.clone(), expected_revision));
            self.core().claim_command(self, request, observed).await
        }

        async fn renew_command_claim(
            &self,
            claim: &CommandClaim,
            now: String,
            expires_at: String,
        ) -> Result<(), CommandLedgerError> {
            self.core().renew_claim(self, claim, now, expires_at).await
        }

        async fn release_command_claim(
            &self,
            claim: &CommandClaim,
            now: String,
        ) -> Result<(), CommandLedgerError> {
            self.core().release_claim(self, claim, now).await
        }

        async fn reject_command(
            &self,
            claim: &CommandClaim,
            code: CommandFailureCode,
            now: String,
        ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
            self.core().reject_claim(self, claim, code, now).await
        }
    }

    /// Fence the present parent of this Agent in the refusing transaction.
    pub(in crate::store) async fn fence_refused_parent(
        store: &MongoSandboxStore,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let core = store.core();
        let agent = core
            .load_command_agent(agents::REPAIRS, agent, session)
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
        Ok(budget::release_unexecuted(store, command, session).await?)
    }
}
/// Worker writes for the callers that still live in this crate.
pub(in crate::store) mod worker_apply {
    use super::{audit, reserve, worker::Change, ApplyError, MongoSandboxStore};
    use crate::store::{agent_conversation_store::ApplyError as ConversationError, agents};
    use cma_core_store::{
        agent_commands::worker_writes::CommandWriteEffects,
        sandbox_storage::agent_records::AgentRowRepairs,
    };
    use layer2_core::sandbox::{
        agent_io::{
            AdmittedAgentCommand, CommandAuthorizationAudit, CommandClaim, CommandLane,
            CommandLedgerError,
        },
        Agent,
    };
    use mongodb::{
        bson::Document, error::Error, options::WriteModel, results::VerboseBulkWriteResult,
        ClientSession, Collection,
    };

    impl CommandWriteEffects for MongoSandboxStore {
        fn agent_row_repairs(&self) -> AgentRowRepairs {
            agents::REPAIRS
        }

        async fn release_unexecuted(
            &self,
            command: &AdmittedAgentCommand,
            session: &mut ClientSession,
        ) -> Result<(), ApplyError> {
            crate::store::budget::release_unexecuted(self, command, session)
                .await
                .map_err(|error| match error {
                    ConversationError::Driver(error) => ApplyError::Driver(error),
                    _ => ApplyError::Domain(CommandLedgerError::Unavailable),
                })
        }

        async fn ordered_writes(
            &self,
            models: Vec<WriteModel>,
            session: &mut ClientSession,
        ) -> Result<Option<VerboseBulkWriteResult>, Error> {
            reserve::try_ordered_writes(self, models, session).await
        }

        fn audit_rows(&self) -> &Collection<Document> {
            &self.command_authorization_audits
        }

        fn audit_document(
            &self,
            audit: &CommandAuthorizationAudit,
        ) -> Result<Document, CommandLedgerError> {
            audit::document(audit)
        }
    }

    pub(in crate::store) async fn apply(
        store: &MongoSandboxStore,
        change: &Change,
        session: &mut ClientSession,
    ) -> Result<super::worker::TransactionResult, ApplyError> {
        store
            .core()
            .change_command_in_session(store, change, session)
            .await
    }

    pub(super) async fn load_claim(
        store: &MongoSandboxStore,
        claim: &CommandClaim,
        now: &str,
        session: &mut ClientSession,
    ) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
        store.core().load_claimed_command(claim, now, session).await
    }

    pub(super) async fn claim_interrupt(
        store: &MongoSandboxStore,
        agent: &Agent,
        proposed: &CommandClaim,
        observed: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
        store
            .core()
            .claim_observed_interrupt(agent, proposed, observed, session)
            .await
    }

    pub(in crate::store) async fn write_interrupt(
        store: &MongoSandboxStore,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        lane: &CommandLane,
        audit: &CommandAuthorizationAudit,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .write_interrupt_dispatch(store, command, expected_revision, lane, audit, session)
            .await
    }

    pub(in crate::store) async fn write(
        store: &MongoSandboxStore,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        lane: &CommandLane,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .write_command_and_lane(store, command, expected_revision, lane, session)
            .await
    }

    pub(super) async fn write_command(
        store: &MongoSandboxStore,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .write_released_command(store, command, expected_revision, session)
            .await
    }
}

pub(in crate::store) use cma_core_store::agent_commands::pickup::pending_interrupt_index;
pub(super) use indexes::ensure_indexes;
pub(super) use lane_records::read as read_command_lane;
#[cfg(test)]
pub(super) use records::document as command_document;
pub(super) use records::read as read_command;

pub(super) use cma_core_store::agent_commands::command_review;
pub(in crate::store) use cma_core_store::agent_commands::lane_records;
pub use cma_core_store::agent_commands::ApplyError;

impl From<super::agent_conversation_store::ApplyError> for ApplyError {
    fn from(error: super::agent_conversation_store::ApplyError) -> Self {
        use super::agent_conversation_store::ApplyError as ConversationError;
        use layer2_core::sandbox::store::SandboxStoreError;

        match error {
            ConversationError::Driver(error) => Self::Driver(error),
            ConversationError::Domain(SandboxStoreError::Budget(reason)) => {
                CommandLedgerError::Budget(reason).into()
            }
            ConversationError::Domain(SandboxStoreError::AdmissionPaused) => {
                CommandLedgerError::AdmissionPaused.into()
            }
            ConversationError::Domain(SandboxStoreError::SessionCapacityUnavailable) => {
                CommandLedgerError::SessionCapacityUnavailable.into()
            }
            _ => CommandLedgerError::Unavailable.into(),
        }
    }
}

use cma_core_store::agent_commands::{
    pickup::ControlCursor,
    pickup_page::InterruptEvidence,
    targeted_control::{existing_control, ControlMode},
};

impl InterruptEvidence for MongoSandboxStore {
    async fn read_checked_command(
        &self,
        row: &mongodb::bson::Document,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        self.core().read_checked_command(self, row).await
    }
}

impl MongoSandboxStore {
    pub(crate) async fn pending_interrupts(
        &self,
        owners: Option<Vec<String>>,
        after: Option<ControlCursor>,
        limit: u16,
    ) -> Result<
        (
            Vec<layer2_core::sandbox::agent_io::ScheduledAgentCommand>,
            Option<ControlCursor>,
        ),
        CommandLedgerError,
    > {
        self.core()
            .pending_interrupt_page(
                owners,
                after,
                limit,
                crate::worker_supervision::DISCOVERY_DEADLINE,
                self,
            )
            .await
    }

    async fn response_identity_conflicts(
        &self,
        request: &CommandReservation,
    ) -> Result<bool, CommandLedgerError> {
        let Some(id) = request.response_id.as_ref() else {
            return Ok(false);
        };
        if self.get_response_command(id).await?.is_none() {
            return Ok(false);
        }
        // A concurrent reservation of the same key should enter the normal
        // replay path, which checks the retained authority and fingerprint.
        Ok(self
            .get_admitted_command(&request.scope(), &request.key_sha256)
            .await?
            .is_none())
    }

    async fn reserve_guarded_command(
        &self,
        request: CommandReservation,
        guard: reserve::ReservationGuard<'_>,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_command");
        let result = async {
            request.require_non_channel()?;
            request.validate()?;
            request.require_current_authority()?;
            // Local period-row writers are scheduled for the whole retry loop
            // (concurrency rule 5); the guard drops with this block, before
            // the admission telemetry below is recorded.
            let _platform = match request.envelope.command {
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. } => {
                    self.platform_write_guard().await
                }
                _ => None,
            };
            retry::reserve_command(self, &request, guard).await
        }
        .await;
        observation.reservation(&result);
        if matches!(&result, Ok(CommandReservationResult::Created(_))) {
            self.notify_agent_command_admitted_for_sandbox(&request.parent.sandbox_id);
        }
        result
    }

    pub(super) fn notify_agent_command_admitted(&self) {
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
    }

    pub(in crate::store) fn notify_agent_command_admitted_for_sandbox(
        &self,
        sandbox_id: &layer2_core::SandboxId,
    ) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.command_committed(sandbox_id);
        } else {
            self.notify_agent_command_admitted();
        }
    }

    pub(in crate::store) fn notify_revived_agents(
        &self,
        sandbox_id: &layer2_core::SandboxId,
        ready_agents: Vec<layer2_core::AgentId>,
    ) {
        for agent_id in ready_agents {
            let _ = self.agent_turn_terminal.send(agent_id);
        }
        self.notify_agent_command_admitted_for_sandbox(sandbox_id);
    }
}

pub(super) use cma_core_store::agent_commands::command_review::command_requires_review;

fn response_lookup_failure(error: mongodb::error::Error) -> CommandLedgerError {
    use mongodb::error::ErrorKind;
    let reason = match error.kind.as_ref() {
        ErrorKind::Command(_) => "command",
        ErrorKind::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => "io_timeout",
        ErrorKind::Io(_) => "io",
        ErrorKind::ServerSelection { .. } => "server_selection",
        ErrorKind::ConnectionPoolCleared { .. } => "connection_pool_cleared",
        ErrorKind::InvalidResponse { .. } => "invalid_response",
        _ => "driver",
    };
    tracing::warn!(
        reason,
        driver_code = crate::store::driver_code(&error),
        "Response command lookup failed"
    );
    CommandLedgerError::Unavailable
}

#[async_trait::async_trait]
impl AgentCommandStore for MongoSandboxStore {
    async fn reserve_interrupting_message(
        &self,
        request: layer2_core::sandbox::agent_io::InterruptingMessageReservation,
    ) -> Result<layer2_core::sandbox::agent_io::AdmittedInterruptingMessage, CommandLedgerError>
    {
        let mut observation =
            crate::telemetry::work::Admission::new("reserve_interrupting_message");
        let sandbox_id = request.message.parent.sandbox_id.clone();
        let result = self
            .core()
            .reserve_interrupting_message(self, request)
            .await;
        if result
            .as_ref()
            .is_ok_and(|accepted| !accepted.message.status.is_terminal())
        {
            self.notify_agent_command_admitted_for_sandbox(&sandbox_id);
        }
        observation.result(&result);
        result
    }

    fn supports_queued_interrupt(&self) -> bool {
        true
    }

    async fn reserve_queued_interrupt(
        &self,
        request: QueuedInterruptReservation,
    ) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_queued_interrupt");
        let sandbox_id = request.pair.message.parent.sandbox_id.clone();
        let result = self.core().reserve_queued_interrupt(self, request).await;
        if result
            .as_ref()
            .is_ok_and(|accepted| !accepted.pair.message.status.is_terminal())
        {
            self.notify_agent_command_admitted_for_sandbox(&sandbox_id);
        }
        observation.result(&result);
        result
    }

    async fn edit_queued_input(
        &self,
        request: layer2_core::sandbox::agent_io::QueuedInputReservation,
    ) -> Result<layer2_core::sandbox::agent_io::QueuedInputOutcome, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("edit_queued_input");
        let result = self.core().edit_queued_input(self, request).await;
        observation.result(&result);
        result
    }
    async fn list_queued_inputs(
        &self,
        agent_id: &layer2_core::AgentId,
    ) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
        self.core().list_queued_inputs(agent_id).await
    }

    async fn cancel_queued_response(
        &self,
        request: layer2_core::sandbox::agent_io::QueuedCancellationReservation,
    ) -> Result<layer2_core::sandbox::agent_io::QueuedCancellationOutcome, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("cancel_queued_response");
        let result = self.core().withdraw_queued_response(self, request).await;
        observation.result(&result);
        result
    }

    async fn reserve_targeted_control(
        &self,
        request: layer2_core::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<layer2_core::sandbox::agent_io::AdmittedTargetedControl, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_targeted_control");
        let sandbox_id = request.command.parent.sandbox_id.clone();
        let result = async {
            let found = self
                .core()
                .targeted_control(self, request, ControlMode::Reserve)
                .await?;
            existing_control(found).ok_or(CommandLedgerError::Corrupt)
        }
        .await;
        if result
            .as_ref()
            .is_ok_and(|accepted| !accepted.record.status.is_terminal())
        {
            self.notify_agent_command_admitted_for_sandbox(&sandbox_id);
        }
        observation.result(&result);
        result
    }

    async fn lookup_targeted_control(
        &self,
        request: layer2_core::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<Option<layer2_core::sandbox::agent_io::AdmittedTargetedControl>, CommandLedgerError>
    {
        self.core()
            .targeted_control(self, request, ControlMode::Lookup)
            .await
            .map(existing_control)
    }

    async fn inspect_targeted_control(
        &self,
        request: layer2_core::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<layer2_core::sandbox::agent_io::TargetedControlInspection, CommandLedgerError> {
        self.core()
            .targeted_control(self, request, ControlMode::Inspect)
            .await
    }

    async fn get_admitted_command(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let row = self
            .core()
            .admitted_command_row(scope, key_sha256)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        self.core().read_optional_command(self, row).await
    }

    async fn read_control_receipt(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<layer2_core::sandbox::agent_io::AdmittedTargetedControl>, CommandLedgerError>
    {
        self.core()
            .read_targeted_control(self, scope, key_sha256)
            .await
    }

    async fn get_external_event_command(
        &self,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let row = self
            .core()
            .external_event_command_row(key)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        self.core().read_optional_command(self, row).await
    }

    async fn get_operation_command(
        &self,
        agent_id: &layer2_core::AgentId,
        operation_sequence: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let first = self
            .core()
            .operation_command_row(agent_id, operation_sequence)
            .await?;
        self.core().read_optional_command(self, first).await
    }

    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let row = self
            .core()
            .response_command_row(id)
            .await
            .map_err(response_lookup_failure)?;
        self.core().read_optional_command(self, row).await
    }

    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::Exact)
            .await
    }

    async fn reserve_guild_launch(
        &self,
        request: CommandReservation,
        admission: &layer2_core::guild_shares::launch::GuildLaunchAdmission,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::GuildLaunch(admission))
            .await
    }

    async fn reserve_retained_append(
        &self,
        request: CommandReservation,
        observed: &layer2_core::sandbox::Agent,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::RetainedAppend(observed))
            .await
    }

    async fn reserve_command_at_sandbox_fence(
        &self,
        request: CommandReservation,
        expected_fence: u64,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::Sandbox(expected_fence))
            .await
    }

    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let row = self
            .core()
            .command_row(id)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        self.core().read_optional_command(self, row).await
    }

    async fn get_command_for_read(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<(AdmittedAgentCommand, bool)>, CommandLedgerError> {
        let row = self
            .core()
            .command_row(id)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let Some(row) = row else { return Ok(None) };
        let command = self.core().read_checked_command(self, &row).await?;
        let needs_review = command_requires_review(&command, &row);
        Ok(Some((command, needs_review)))
    }

    fn receipt_snapshot<'a>(
        &'a self,
        agent: &'a layer2_core::AgentId,
        id: &'a AgentCommandId,
    ) -> Option<layer2_core::sandbox::agent_io::ReceiptSnapshotRead<'a>> {
        Some(Box::pin(async move {
            let (snapshot, row) = super::resource_access::read_for_receipt(self, agent, id).await?;
            let command = async {
                let row = row.ok_or(CommandLedgerError::NotFound)?;
                let record = self.core().read_checked_command(self, &row).await?;
                Ok(layer2_core::sandbox::agent_observation::ObservedCommand {
                    review_required: command_requires_review(&record, &row),
                    record,
                })
            }
            .await;
            Ok((snapshot, command))
        }))
    }

    async fn command_review_page(
        &self,
        agent: &layer2_core::AgentId,
        owner: &layer2_core::SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<layer2_core::sandbox::store::Page<AdmittedAgentCommand>, CommandLedgerError> {
        self.core()
            .owner_command_review_page(agent, owner, after, limit)
            .await
    }

    async fn response_source_matches(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<bool, CommandLedgerError> {
        let Some(binding) =
            layer2_core::sandbox::agent_io::CommandOutputBinding::from_record(command)
        else {
            return Ok(true);
        };
        let (fence, turn) = super::agent_log_store::command_points(self, &binding)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        Ok(binding.verify(fence.as_ref(), turn.as_ref()).is_ok())
    }

    fn supports_folded_outer_claim(&self) -> bool {
        true
    }

    async fn reserve_direct_personal_command(
        &self,
        request: layer2_core::sandbox::agent_io::DirectPersonalCommandRequest,
    ) -> Result<layer2_core::sandbox::agent_io::DirectPersonalCommandOutcome, CommandLedgerError>
    {
        reserve::direct::run(self, request).await
    }
}

#[cfg(test)]
mod mongo_contracts {
    use super::{lane_record_tests, retry_tests, startup_tests};
    use layer2_core::sandbox::{Agent, AgentStatus, AgentStopReason};
    use mongodb::bson::{doc, Document};

    pub(super) fn stop_agent_mutation(agent: &Agent, at: &str) -> Document {
        let mut stopped = agent.clone();
        stopped
            .transition(
                AgentStatus::Stopped,
                at.into(),
                Some(AgentStopReason::Owner),
            )
            .unwrap();
        let fields = super::super::agents::agent_replacement_fields(&stopped).unwrap();
        doc! {"$set": fields}
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c4_turn_replay_owns_one_debit() {
        retry_tests::exercise_replay_race().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn captured_sandbox_fence_guards_only_fresh_admission() {
        retry_tests::exercise_sandbox_fenced_admission().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn captured_sandbox_fence_accepts_settled_parent_counters() {
        super::reserve::fences::exercise_retained_sandbox_fences().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c4_paused_turns_share_revive_and_settle_on_timeout() {
        retry_tests::exercise_revive_release(true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn revive_release_matches_the_original_operation() {
        retry_tests::exercise_revive_release(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn cancelled_pause_releases_only_its_parked_messages() {
        retry_tests::exercise_cancelled_pause_release().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn successor_startup_cannot_release_a_predecessor_prompt() {
        startup_tests::exercise_startup_release().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn settle_unfinished_covers_historical_and_canonical_states() {
        lane_record_tests::exercise_destructive_settlement().await;
    }
}
