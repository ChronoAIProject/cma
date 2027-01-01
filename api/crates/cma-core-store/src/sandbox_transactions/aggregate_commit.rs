//! Commit one Sandbox aggregate with its event and find out what a lost reply left behind.
//!
//! The records of other owners are passed as functions. They run in the same
//! session at their original place.

use super::command_revival::{require_current_revival, RevivalReceipt};
use super::launch_repair_receipt::{GuardRead, LaunchRepairReceipt};
use super::phase_write::{
    abort_attempt, driver_error, observe_commit, store_error, unavailable, TransactionMeasurement,
};
use super::phase_write_rules::{
    phase_next, phase_outcome, readback_outcome, MeasuredOutcome, PhaseNext, PhaseResult,
};
use super::receipt_reconciliation::{receipt_reconciles, ReceiptReadback};
use super::repository_failure::{
    qualify_retirement_seal, seal_answer, seal_filter, RepositoryFailure, RepositoryFailureCalls,
};
use super::retirement_seal::{RetirementOutcome, RetirementReceipt};
use super::sandbox_save::{save_error, SandboxSave, SandboxSaveCalls, SavedSandbox};
use super::sandbox_save_rules::revision_follows;
use super::{conflict, ApplyError};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::credit_standing::CreditPreflight;
use crate::sandbox_storage::agent_records::agent_document;
use crate::sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts;
use crate::sandbox_transaction_validation::validate_transaction;
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::work_lease_update::{
    replacement, sandbox_matches, workspace_matches, OWN_RUNTIME_VERSIONS,
};
use crate::work_publication::{self, fence_transaction, FenceError};
use crate::work_schema::envelope::query;
use crate::workspaces::{read_workspace, workspace_replacement_fields};
use crate::worktrees::rules::cas_matched_one;
use crate::worktrees::{read_worktree, worktree_document};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use cma_kit_mongo::signed;
use cma_kit_mongo::transactions::is_transient;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::CommandRevivalAuthorization;
use layer2_core::sandbox::store::{SandboxStoreError, SandboxTransaction, SandboxTransactionError};
use layer2_core::sandbox::{
    Agent, ProvisioningExecution, Sandbox, SandboxEvent, SandboxEventKind, SandboxOrigin,
    Workspace, Worktree,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};
use serde::de::DeserializeOwned;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[doc(hidden)]
pub mod rules;
use rules::{
    aggregate_refusal, body_failure, commit_wakes, readback_next, repair_is_measured,
    row_is_stored, save_payer, seal_wakes, AggregateChange, AggregateEvent, AggregateOrigin,
    AggregateRefusal, CommitWakes, FoundPart, ReadbackNext, SavePayer,
};

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;
type Decoder<T> = fn(&Document) -> Result<T, SandboxStoreError>;
/// Whose standing one transaction reads, with the saved Sandbox and the revision before it.
pub type TransactionPayer<'a> = SavePayer<(&'a Sandbox, u64), &'a CommandRevivalAuthorization>;
/// The seal that a confirmed commit left, or why it stays unresolved.
pub type ReadbackResult = Result<Option<RetirementOutcome>, SandboxTransactionError>;

/// The steps that belong to other owners. `G` names a guard of a credential,
/// `O` is the stored operation and `M` measures the repair of a launch.
pub struct AggregateCalls<S, G, O, M> {
    pub read_sandbox: Decoder<Sandbox>,
    pub read_agent: Decoder<Agent>,
    /// Whether the Create of this Sandbox row owns the work of the Workspace.
    pub create_owns_workspace: fn(&Document, &Workspace) -> bool,
    pub measure: fn() -> M,
    /// Read the standing of this payer before the transaction.
    pub credit: for<'a> fn(&'a S, TransactionPayer<'a>) -> BoxFuture<'a, Option<CreditPreflight>>,
    /// Whether a failure of the driver inside the transaction may be repeated.
    pub repeatable: fn(&mongodb::error::Error) -> bool,
    pub save: for<'a> fn(&'a S) -> SandboxSaveCalls<'a, S, RevivalReceipt, G>,
    pub failure: RepositoryFailureCalls<S, O>,
    /// Write the next event of the Sandbox with its usage.
    pub append_event: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
    ) -> Step<'a, SandboxEvent>,
    pub read_guard: for<'a> fn(&'a S, &'a mut ClientSession, &'a G) -> BoxFuture<'a, GuardRead>,
    pub read_seal: Decoder<(Sandbox, RetirementReceipt)>,
    /// Wait for the readback within its bound. The text names a missed bound.
    pub await_readback: fn(
        BoxFuture<'static, ReadbackResult>,
    ) -> BoxFuture<'static, Result<ReadbackResult, String>>,
}

/// What the readback of an unknown commit looks for.
#[doc(hidden)]
pub enum AggregateReceipt<G> {
    Children(SandboxEvent),
    Sandbox(Box<SavedSandbox<RevivalReceipt, G>>),
    Workspace(SandboxEvent, Option<RetirementOutcome>),
}

/// What the snapshot of an unknown commit shows.
#[doc(hidden)]
#[derive(Debug)]
pub enum Readback {
    Missing,
    Confirmed(Option<RetirementOutcome>),
}

impl CoreStore {
    /// Commit one aggregate and name the workers that have something to do now.
    ///
    /// The successful return includes an unknown commit that its readback found.
    // formal: blocked — Start, write and commit within the bounded attempts, and read an unknown commit back. | MongoDB driver and async function | Decided by sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts, sandbox_transactions::aggregate_commit::rules::body_failure, sandbox_transactions::phase_write_rules::phase_next, sandbox_transactions::phase_write_rules::phase_outcome and sandbox_transactions::aggregate_commit::rules::commit_wakes. | aggregate_commit::an_invalid_aggregate_starts_no_transaction
    pub async fn commit_aggregate<S, G, O, M>(
        &self,
        store: &S,
        transaction: SandboxTransaction,
        calls: AggregateCalls<S, G, O, M>,
    ) -> Result<CommitWakes, SandboxTransactionError>
    where
        S: Clone + Send + Sync + 'static,
        G: Send + Sync + 'static,
        O: DeserializeOwned + Send + Sync + 'static,
        M: TransactionMeasurement + 'static,
    {
        validate_transaction(&transaction)?;
        let change = aggregate_change(&transaction);
        let measured = is_measured_repair(&transaction);
        let credit = (calls.credit)(store, transaction_payer(&transaction)).await;
        let mut last_error = None;
        for attempt in retirement_receipt_attempts() {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let mut session = match self.database().client().start_session().await {
                Ok(session) => session,
                Err(error) => {
                    let result = start_failure(&error);
                    if phase_next(result) == PhaseNext::Retry {
                        last_error = Some(error);
                        continue;
                    }
                    return Err(aggregate_error(result, error));
                }
            };
            let measurement = measured.then(calls.measure);
            let scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) => {
                    let result = start_failure(&error);
                    finish(measurement, phase_outcome(result));
                    if phase_next(result) == PhaseNext::Retry {
                        last_error = Some(error);
                        continue;
                    }
                    return Err(aggregate_error(result, error));
                }
            };
            let receipt = match self
                .write_aggregate(store, scope, &transaction, credit.as_ref(), &calls)
                .await
            {
                Ok(receipt) => receipt,
                Err(error) => {
                    let result = body_failure(driver_error(&error), calls.repeatable);
                    let _ = abort_attempt(&mut session, measurement, phase_outcome(result)).await;
                    match error {
                        ApplyError::Driver(error) if phase_next(result) == PhaseNext::Retry => {
                            last_error = Some(error);
                            continue;
                        }
                        error => return Err(store_error(error).into()),
                    }
                }
            };
            let committed = commit_transaction(&mut session).await;
            let result = observe_commit(&committed);
            match (phase_next(result), committed) {
                (_, CommitOutcome::Committed) => {
                    finish(measurement, phase_outcome(result));
                    return Ok(commit_wakes(change, receipt.wakes()));
                }
                (PhaseNext::ReadBack, CommitOutcome::Unknown(error)) => {
                    let Some(snapshot) = session.operation_time() else {
                        finish(measurement, phase_outcome(result));
                        return Err(SandboxTransactionError::Unresolved(format!(
                            "sandbox transaction commit remained unknown without an operation time: {error}"
                        )));
                    };
                    let written = (transaction, receipt);
                    let found = self
                        .confirm_aggregate(store, written, snapshot, error.to_string(), calls)
                        .await;
                    finish(measurement, readback_outcome(found.is_ok()));
                    let seal = found?;
                    return Ok(commit_wakes(
                        change,
                        seal_wakes(seal.as_ref().map(seal_answer)),
                    ));
                }
                (PhaseNext::Retry, CommitOutcome::Retry(error)) => {
                    finish(measurement, phase_outcome(result));
                    last_error = Some(error);
                }
                (
                    _,
                    CommitOutcome::Unknown(error)
                    | CommitOutcome::Retry(error)
                    | CommitOutcome::Failed(error),
                ) => {
                    finish(measurement, phase_outcome(result));
                    return Err(aggregate_error(result, error));
                }
            }
        }
        Err(exhausted(last_error.as_ref()))
    }

    /// Fence the work of this process, then write the aggregate with its event.
    // formal: blocked — Write the one aggregate of the command and check its proof before the commit. | MongoDB driver | No choice here. A lost proof refuses the commit. | aggregate_commit::an_invalid_aggregate_starts_no_transaction
    async fn write_aggregate<S, G, O, M>(
        &self,
        store: &S,
        mut scope: TransactionScope<'_>,
        transaction: &SandboxTransaction,
        credit: Option<&CreditPreflight>,
        calls: &AggregateCalls<S, G, O, M>,
    ) -> Result<AggregateReceipt<G>, ApplyError>
    where
        S: Sync,
        O: DeserializeOwned + Send + Sync,
    {
        fence_transaction(
            self,
            scope.session(),
            calls.create_owns_workspace,
            calls.read_sandbox,
        )
        .await
        .map_err(fence_error)?;
        let receipt = match transaction {
            SandboxTransaction::CreateWorktreeAndAgent {
                worktree,
                agent,
                event_at,
                event,
            } => {
                let session = scope.release();
                self.write_children(session, worktree, agent).await?;
                let (at, kind) = (event_at.clone(), event.clone());
                AggregateReceipt::Children(
                    (calls.append_event)(store, session, &worktree.sandbox_id, at, kind).await?,
                )
            }
            SandboxTransaction::SaveSandboxAndAppend {
                command_revival,
                released_runtime,
                expected_revision,
                sandbox,
                event_at,
                event,
            } => {
                let save = SandboxSave {
                    command_revival: command_revival.as_deref(),
                    released_runtime: released_runtime.as_ref(),
                    expected_revision: *expected_revision,
                    sandbox,
                    event_at,
                    event,
                    credit,
                };
                AggregateReceipt::Sandbox(Box::new(
                    self.save_sandbox_in(scope.release(), save, (calls.save)(store))
                        .await?,
                ))
            }
            SandboxTransaction::SaveWorkspaceAndAppend {
                repository_runtime,
                expected_revision,
                workspace,
                event_at,
                event,
            } => {
                let session = scope.session();
                let before = self
                    .save_workspace(session, *expected_revision, workspace, calls.read_sandbox)
                    .await?;
                let (at, kind) = (event_at.clone(), event.clone());
                let event =
                    (calls.append_event)(store, session, &workspace.sandbox_id, at, kind).await?;
                let seal = match repository_runtime {
                    Some(runtime) => {
                        let failure = RepositoryFailure {
                            before: &before,
                            failed: workspace,
                            runtime,
                            at: event_at,
                        };
                        self.settle_repository_failure(store, &mut scope, failure, &calls.failure)
                            .await?
                    }
                    None => None,
                };
                AggregateReceipt::Workspace(event, seal)
            }
        };
        require_current_revival(transaction).map_err(ApplyError::Domain)?;
        Ok(receipt)
    }

    // formal: blocked — Write the Worktree, then its Agent. | MongoDB driver | No choice here. A taken key is a duplicate. | aggregate_commit::an_invalid_aggregate_starts_no_transaction
    async fn write_children(
        &self,
        session: &mut ClientSession,
        worktree: &Worktree,
        agent: &Agent,
    ) -> Result<(), ApplyError> {
        self.worktree_rows()
            .insert_one(worktree_document(worktree).map_err(ApplyError::Domain)?)
            .session(&mut *session)
            .await
            .map_err(save_error)?;
        self.agents()
            .insert_one(agent_document(agent).map_err(ApplyError::Domain)?)
            .session(&mut *session)
            .await
            .map_err(save_error)?;
        Ok(())
    }

    /// Replace the Workspace of the expected revision and return the one before.
    // formal: blocked — Read the Workspace, check its parent and its execution, then write the next revision. | MongoDB driver and Layer 2 Workspace aggregate | Decided by sandbox_transactions::sandbox_save_rules::revision_follows and worktrees::rules::cas_matched_one. | aggregate_commit::a_workspace_is_saved_at_its_own_revision
    async fn save_workspace(
        &self,
        session: &mut ClientSession,
        expected_revision: u64,
        workspace: &Workspace,
        read_sandbox: Decoder<Sandbox>,
    ) -> Result<Workspace, ApplyError> {
        if !revision_follows(expected_revision, workspace.revision) {
            return Err(conflict());
        }
        let row = self
            .workspaces()
            .find_one(doc! { "_id": workspace.id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = read_workspace(&row).map_err(ApplyError::Domain)?;
        self.check_workspace_ready_parent(session, &current, workspace, read_sandbox)
            .await?;
        ProvisioningExecution::validate_successor(current.work.execution, workspace.work.execution)
            .map_err(|_| conflict())?;
        let fields = workspace_replacement_fields(workspace).map_err(ApplyError::Domain)?;
        let advanced = self
            .workspaces()
            .update_one(
                workspace_save_filter(expected_revision, workspace.id.as_str())?,
                replacement(fields, OWN_RUNTIME_VERSIONS),
            )
            .session(&mut *session)
            .await
            .map_err(save_error)?;
        if !cas_matched_one(advanced.matched_count) {
            return Err(conflict());
        }
        Ok(current)
    }

    /// Look for the whole aggregate at the time of the unknown commit.
    #[doc(hidden)]
    // formal: blocked — Read the snapshot in a task of its own and keep the first error of the commit. | MongoDB driver and async function | No choice here. A missed bound and a missing part both stay unresolved. | aggregate_commit::a_missed_bound_keeps_the_error_of_the_commit
    pub async fn confirm_aggregate<S, G, O, M>(
        &self,
        store: &S,
        (transaction, receipt): (SandboxTransaction, AggregateReceipt<G>),
        snapshot: Timestamp,
        commit_error: String,
        calls: AggregateCalls<S, G, O, M>,
    ) -> ReadbackResult
    where
        S: Clone + Send + Sync + 'static,
        G: Send + Sync + 'static,
        O: 'static,
        M: 'static,
    {
        let (core, store) = (self.clone(), store.clone());
        let (await_readback, unresolved) = (calls.await_readback, commit_error.clone());
        let readback = async move {
            let found = core
                .read_aggregate_back(&store, &transaction, receipt, snapshot, &calls)
                .await
                .map_err(|error| SandboxTransactionError::Unresolved(error.to_string()))?;
            match found {
                Readback::Confirmed(seal) => Ok(seal),
                Readback::Missing => Err(SandboxTransactionError::Unresolved(format!(
                    "sandbox transaction commit remained unknown: {unresolved}"
                ))),
            }
        };
        await_readback(Box::pin(readback))
            .await
            .map_err(|bound| missed_bound(&bound, &commit_error))?
    }

    #[doc(hidden)]
    // formal: blocked — Read what the receipt names in one snapshot and ask the receipt rule. | MongoDB driver | receipt_reconciliation::receipt_reconciles decides confirmation. A receipt of another command is corrupt. | aggregate_commit::an_unanswered_readback_confirms_nothing
    pub async fn read_aggregate_back<S: Sync, G: Sync, O, M>(
        &self,
        store: &S,
        transaction: &SandboxTransaction,
        receipt: AggregateReceipt<G>,
        snapshot: Timestamp,
        calls: &AggregateCalls<S, G, O, M>,
    ) -> Result<Readback, SandboxStoreError> {
        let mut session = self
            .database()
            .client()
            .start_session()
            .snapshot(true)
            .snapshot_time(snapshot)
            .await
            .map_err(unavailable)?;
        let session = &mut session;
        match (transaction, receipt) {
            (
                SandboxTransaction::CreateWorktreeAndAgent {
                    worktree, agent, ..
                },
                AggregateReceipt::Children(event),
            ) => {
                let (worktree_matches, agent_matches) = self
                    .read_children_back(session, worktree, agent, calls.read_agent)
                    .await?;
                let event_stored = self
                    .event_stored_after_rows(session, agent_matches, &event)
                    .await?;
                Ok(receipt_readback(
                    ReceiptReadback::Create {
                        worktree_matches,
                        agent_matches,
                        event_stored,
                    },
                    None,
                ))
            }
            (
                SandboxTransaction::SaveSandboxAndAppend { sandbox, .. },
                AggregateReceipt::Sandbox(saved),
            ) => {
                let (repair_matches, revival_matches, sandbox_matches) = self
                    .saved_sandbox_readback(store, session, sandbox, &saved, calls)
                    .await?;
                let event_stored = self
                    .event_stored_after_rows(session, sandbox_matches, &saved.event)
                    .await?;
                Ok(receipt_readback(
                    ReceiptReadback::SaveSandbox {
                        repair_matches,
                        revival_matches,
                        sandbox_matches,
                        event_stored,
                    },
                    None,
                ))
            }
            (
                SandboxTransaction::SaveWorkspaceAndAppend { workspace, .. },
                AggregateReceipt::Workspace(event, seal),
            ) => {
                let stored = snapshot_row(&self.workspaces(), workspace.id.as_str(), session)
                    .await?
                    .as_ref()
                    .map(read_workspace)
                    .transpose()?;
                let workspace_matches = workspace_matches(stored.as_ref(), workspace);
                let event_stored = self
                    .event_stored_after_rows(session, workspace_matches, &event)
                    .await?;
                let (retirement_matches, retirement) = match seal {
                    Some(seal) if event_stored => {
                        match self.seal_is_stored(session, seal, calls.read_seal).await? {
                            Readback::Confirmed(retirement) => (Some(true), retirement),
                            Readback::Missing => (Some(false), None),
                        }
                    }
                    Some(_) => (Some(false), None),
                    None => (None, None),
                };
                Ok(receipt_readback(
                    ReceiptReadback::SaveWorkspace {
                        workspace_matches,
                        event_stored,
                        retirement_matches,
                    },
                    retirement,
                ))
            }
            _ => Err(SandboxStoreError::Corrupt(
                "transaction receipt kind does not match its command".into(),
            )),
        }
    }

    // formal: blocked — Read both rows, then compare each with the written one. | MongoDB driver and Layer 2 aggregates | The checked readback progression stops after a Worktree mismatch, row_is_stored compares each row and receipt_reconciliation::receipt_reconciles decides confirmation. | aggregate_commit::an_unanswered_readback_confirms_nothing
    async fn read_children_back(
        &self,
        session: &mut ClientSession,
        worktree: &Worktree,
        agent: &Agent,
        read_agent: Decoder<Agent>,
    ) -> Result<(bool, bool), SandboxStoreError> {
        let stored_worktree = snapshot_row(&self.worktree_rows(), worktree.id.as_str(), session)
            .await?
            .as_ref()
            .map(read_worktree)
            .transpose()?;
        let stored_agent = snapshot_row(&self.agents(), agent.id.as_str(), session)
            .await?
            .as_ref()
            .map(read_agent)
            .transpose()?;
        let worktree_matches =
            row_is_stored(stored_worktree.as_ref(), worktree, |stored, written| {
                stored == written
            });
        if readback_next(FoundPart::Rows(worktree_matches)) == ReadbackNext::Missing {
            return Ok((false, false));
        }
        let agent_matches = row_is_stored(stored_agent.as_ref(), agent, |stored, written| {
            stored == written
        });
        Ok((worktree_matches, agent_matches))
    }

    /// The repair, the receipt of the command and the Sandbox itself, in this order.
    // formal: blocked — Read the row and ask every receipt of the save. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::aggregate_commit::rules::readback_next. | aggregate_commit::an_unanswered_readback_confirms_nothing
    async fn saved_sandbox_readback<S: Sync, G: Sync, O, M>(
        &self,
        store: &S,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        saved: &SavedSandbox<RevivalReceipt, G>,
        calls: &AggregateCalls<S, G, O, M>,
    ) -> Result<(bool, bool, bool), SandboxStoreError> {
        let row = snapshot_row(&self.sandboxes(), sandbox.id.as_str(), session).await?;
        if let Some(repair) = &saved.repair {
            let found = repair_is_stored(
                store,
                session,
                (row.as_ref(), sandbox),
                repair,
                calls.read_guard,
            )
            .await?;
            if readback_next(FoundPart::Repair(found)) == ReadbackNext::Missing {
                return Ok((false, false, false));
            }
        }
        let stored = row.as_ref().map(calls.read_sandbox).transpose()?;
        let command = self
            .confirm_command_revival(session, saved.revival.as_ref())
            .await?;
        if readback_next(FoundPart::Command(command)) == ReadbackNext::Missing {
            return Ok((true, false, false));
        }
        Ok((true, true, sandbox_matches(stored.as_ref(), sandbox)))
    }

    // formal: blocked — Look for the event only after its rows. | MongoDB driver | Decided by sandbox_transactions::aggregate_commit::rules::readback_next. | aggregate_commit::rows_that_differ_need_no_event
    async fn event_stored_after_rows(
        &self,
        session: &mut ClientSession,
        rows: bool,
        event: &SandboxEvent,
    ) -> Result<bool, SandboxStoreError> {
        if readback_next(FoundPart::Rows(rows)) == ReadbackNext::Missing {
            return Ok(false);
        }
        Ok(self
            .confirm_sandbox_event_in(event, session)
            .await?
            .is_some())
    }

    #[doc(hidden)]
    // formal: blocked — Use the observed event to retain the receipt's seal. | MongoDB driver | Decided by sandbox_transactions::aggregate_commit::rules::readback_next. | aggregate_commit::rows_that_differ_need_no_event
    pub async fn event_after_rows(
        &self,
        session: &mut ClientSession,
        rows: bool,
        event: &SandboxEvent,
        seal: Option<RetirementOutcome>,
    ) -> Result<Readback, SandboxStoreError> {
        let part = FoundPart::Event {
            found: self.event_stored_after_rows(session, rows, event).await?,
            sealed: seal.is_some(),
        };
        Ok(match readback_next(part) {
            ReadbackNext::Missing => Readback::Missing,
            _ => Readback::Confirmed(seal),
        })
    }

    /// The seal as the snapshot shows it.
    // formal: blocked — Read the sealed row with exactly this receipt. | MongoDB driver and BSON | Decided by sandbox_transactions::aggregate_commit::rules::readback_next. | aggregate_commit::an_unanswered_readback_confirms_nothing
    async fn seal_is_stored(
        &self,
        session: &mut ClientSession,
        seal: RetirementOutcome,
        read_seal: Decoder<(Sandbox, RetirementReceipt)>,
    ) -> Result<Readback, SandboxStoreError> {
        let row = self
            .sandboxes()
            .find_one(seal_filter(&seal, None)?)
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
            .map_err(unavailable)?;
        match (readback_next(FoundPart::Seal(row.is_some())), row) {
            (ReadbackNext::Confirmed, Some(row)) => {
                let (seal, _) = qualify_retirement_seal(&row, seal, read_seal)?;
                Ok(Readback::Confirmed(Some(seal)))
            }
            _ => Ok(Readback::Missing),
        }
    }
}

// formal: core — Keep the retirement only if the exact observations confirm the receipt. | MongoDB readback evidence | The receipt rule decides success for each kind. | sandbox_transactions::receipt_reconciliation::receipt_reconciles
fn receipt_readback(evidence: ReceiptReadback, retirement: Option<RetirementOutcome>) -> Readback {
    if receipt_reconciles(evidence) {
        Readback::Confirmed(retirement)
    } else {
        Readback::Missing
    }
}

impl<G> AggregateReceipt<G> {
    // formal: core — Ask the rule about the seal of a Workspace. Nothing else seals. | sandbox_transactions::aggregate_commit::rules::seal_wakes
    fn wakes(&self) -> bool {
        seal_wakes(match self {
            AggregateReceipt::Workspace(_, seal) => seal.as_ref().map(seal_answer),
            AggregateReceipt::Children(_) | AggregateReceipt::Sandbox(_) => None,
        })
    }
}

#[doc(hidden)]
// formal: blocked — Read the guard of the repair in the same snapshot. | MongoDB driver | Decided by sandbox_transactions::launch_repair_receipt::rules::launch_repair_guard_route. | aggregate_commit::a_stored_repair_reads_its_guard_for_a_managed_credential_only
pub async fn repair_is_stored<S: Sync, G: Sync>(
    store: &S,
    session: &mut ClientSession,
    (row, sandbox): (Option<&Document>, &Sandbox),
    repair: &LaunchRepairReceipt<G>,
    read_guard: for<'a> fn(&'a S, &'a mut ClientSession, &'a G) -> BoxFuture<'a, GuardRead>,
) -> Result<bool, SandboxStoreError> {
    repair
        .matches(
            session,
            row,
            &sandbox.credential.source,
            |session, guard| read_guard(store, session, guard),
        )
        .await
}

// formal: blocked — Read one row by its identifier in the snapshot. | MongoDB driver | No choice here. An unanswered read is unavailable. | aggregate_commit::an_unanswered_readback_confirms_nothing
async fn snapshot_row(
    rows: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    rows.find_one(doc! { "_id": id })
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(unavailable)
}

/// The Workspace at the expected revision, outside every cleanup, under the
/// claims of this process.
// formal: blocked — Encode the revision and add the claims. | BSON | No choice here. A revision without a stored form is a conflict. | aggregate_commit::a_workspace_is_saved_at_its_own_revision
pub fn workspace_save_filter(expected_revision: u64, id: &str) -> Result<Document, ApplyError> {
    let filter = doc! {
        "_id": id,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "owned_workspace_cleanup_admission_v1": { "$exists": false },
        "revision": signed(expected_revision, "expected workspace revision")
            .map_err(|_| conflict())?,
    };
    work_publication::workspace(filter, id)
        .map(query)
        .map_err(ApplyError::Domain)
}

/// The change of this command without its records.
// formal: blocked — Copy the status and the delivery, and pass the event through its named mapping. | Layer 2 SandboxTransaction | Decided by sandbox_transactions::aggregate_commit::rules::commit_wakes. | aggregate_commit::a_commit_wakes_only_who_has_work
pub fn aggregate_change(transaction: &SandboxTransaction) -> AggregateChange {
    match transaction {
        SandboxTransaction::CreateWorktreeAndAgent { .. } => AggregateChange::Children,
        SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. } => {
            AggregateChange::Sandbox {
                has_operation: sandbox.in_flight_operation().is_some(),
                status: sandbox.status,
                key_delivered: sandbox.credential.delivered,
                event: aggregate_event(event),
            }
        }
        SandboxTransaction::SaveWorkspaceAndAppend {
            repository_runtime,
            workspace,
            event,
            ..
        } => AggregateChange::Workspace {
            names_runtime: repository_runtime.is_some(),
            status: workspace.status,
            event: aggregate_event(event),
        },
    }
}

/// The event under the name that the rules decide. A new kind has to be placed here.
#[doc(hidden)]
// formal: blocked — Name the stored event of Layer 2. | Serde JSON value carried by SandboxEventKind | Decided by sandbox_transactions::aggregate_commit::rules::commit_wakes and sandbox_transactions::aggregate_commit::rules::repair_is_measured. | aggregate_commit::every_stored_event_keeps_its_meaning
pub fn aggregate_event(event: &SandboxEventKind) -> AggregateEvent {
    match event {
        SandboxEventKind::StatusChanged { from, to } => AggregateEvent::StatusChanged {
            from: *from,
            to: *to,
        },
        SandboxEventKind::WorkspaceReady { .. } => AggregateEvent::WorkspaceReady,
        SandboxEventKind::Created
        | SandboxEventKind::WorkspaceCreated { .. }
        | SandboxEventKind::WorkspaceFailed { .. }
        | SandboxEventKind::WorkspaceRemoved { .. }
        | SandboxEventKind::WorktreeCreated { .. }
        | SandboxEventKind::WorktreeRemoved { .. }
        | SandboxEventKind::AgentCreated { .. }
        | SandboxEventKind::AgentStatusChanged { .. }
        | SandboxEventKind::AgentDeleted { .. }
        | SandboxEventKind::CredentialChanged { .. }
        | SandboxEventKind::CredentialRenewalApprovalRequired { .. }
        | SandboxEventKind::ServiceAccessGranted { .. }
        | SandboxEventKind::ServiceAccessRevised { .. }
        | SandboxEventKind::RuntimeRecoveryAdmitted { .. }
        | SandboxEventKind::RuntimeRecoveryQuiesced { .. }
        | SandboxEventKind::PauseCancellationRequested { .. }
        | SandboxEventKind::RecoveryPauseCancelled { .. }
        | SandboxEventKind::Revived
        | SandboxEventKind::HomeRestored { .. }
        | SandboxEventKind::Rotated { .. }
        | SandboxEventKind::Failed { .. }
        | SandboxEventKind::Historical(_) => AggregateEvent::Other,
    }
}

#[doc(hidden)]
// formal: blocked — Name the stored origin of Layer 2. | Serde type SandboxOrigin of Layer 2 | Decided by sandbox_transactions::aggregate_commit::rules::repair_is_measured. | aggregate_commit::every_stored_origin_keeps_its_meaning
pub fn aggregate_origin(origin: &SandboxOrigin) -> AggregateOrigin {
    match origin {
        SandboxOrigin::Manual => AggregateOrigin::Manual,
        SandboxOrigin::Trigger { .. } => AggregateOrigin::Trigger,
        SandboxOrigin::Lifecycle { .. } => AggregateOrigin::Lifecycle,
    }
}

// formal: core — Ask the rule about the saved Sandbox. No other command repairs a launch. | sandbox_transactions::aggregate_commit::rules::repair_is_measured
pub fn is_measured_repair(transaction: &SandboxTransaction) -> bool {
    let SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. } = transaction else {
        return false;
    };
    repair_is_measured(
        aggregate_origin(&sandbox.origin),
        sandbox.status,
        aggregate_event(event),
    )
}

/// The payer whose standing this transaction reads before it starts.
#[doc(hidden)]
// formal: core — Ask the rule about the saved Sandbox and the proof of its command. No other transaction reads a payer. | sandbox_transactions::aggregate_commit::rules::save_payer
pub fn transaction_payer(transaction: &SandboxTransaction) -> TransactionPayer<'_> {
    let SandboxTransaction::SaveSandboxAndAppend {
        command_revival,
        expected_revision,
        sandbox,
        event,
        ..
    } = transaction
    else {
        return SavePayer::Nobody;
    };
    save_payer(
        aggregate_origin(&sandbox.origin),
        sandbox.status,
        aggregate_event(event),
        (&**sandbox, *expected_revision),
        command_revival.as_deref(),
    )
}

/// The Sandbox that the workers are told about.
// formal: blocked — Copy the identifier of the parent. | Layer 2 SandboxTransaction | Every variant names one parent, nothing is chosen. | aggregate_commit::a_commit_wakes_only_who_has_work
pub fn changed_sandbox(transaction: &SandboxTransaction) -> SandboxId {
    match transaction {
        SandboxTransaction::CreateWorktreeAndAgent { agent, .. } => agent.sandbox_id.clone(),
        SandboxTransaction::SaveSandboxAndAppend { sandbox, .. } => sandbox.id.clone(),
        SandboxTransaction::SaveWorkspaceAndAppend { workspace, .. } => {
            workspace.sandbox_id.clone()
        }
    }
}

/// The time at which the server admits a revival.
// formal: blocked — Convert the milliseconds of the server. | Standard library SystemTime | Decided by cma_kit_mongo::integer::unsigned_value. | aggregate_commit::a_revival_before_the_epoch_is_refused
pub fn revival_admitted_at(server_ms: i64) -> Result<SystemTime, SandboxStoreError> {
    cma_kit_mongo::integer::unsigned_value(server_ms)
        .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
        .ok_or(SandboxStoreError::InvalidTransaction(
            "invalid revival time",
        ))
}

// formal: no decision — Name a failed start with the driver's own label.
fn start_failure(error: &mongodb::error::Error) -> PhaseResult {
    PhaseResult::StartFailed {
        transient: is_transient(error),
    }
}

/// The error of an attempt that ends here.
// formal: blocked — Keep the text of the driver in the error that the rule names. | MongoDB driver error | Decided by sandbox_transactions::aggregate_commit::rules::aggregate_refusal. | aggregate_commit::a_sent_commit_stays_unresolved
pub fn aggregate_error(
    result: PhaseResult,
    error: impl std::fmt::Display,
) -> SandboxTransactionError {
    match aggregate_refusal(result) {
        AggregateRefusal::Store => unavailable(error).into(),
        AggregateRefusal::Unresolved => SandboxTransactionError::Unresolved(error.to_string()),
    }
}

// formal: no decision — Name the last error of the driver.
fn exhausted(last_error: Option<&mongodb::error::Error>) -> SandboxTransactionError {
    SandboxTransactionError::Aborted(format!(
        "sandbox transaction exhausted its retry budget: {}",
        last_error.map_or_else(|| "no driver result".into(), ToString::to_string)
    ))
}

// formal: no decision — Name the missed bound with the error of the commit.
fn missed_bound(bound: &str, commit_error: &str) -> SandboxTransactionError {
    SandboxTransactionError::Unresolved(format!("{bound}; ambiguous commit: {commit_error}"))
}

#[doc(hidden)]
// formal: blocked — Keep the refusal and the driver error of the fence. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | stored_kinds::every_error_keeps_its_kind_and_text
pub fn fence_error(error: FenceError) -> ApplyError {
    match error {
        FenceError::Domain(error) => ApplyError::Domain(error),
        FenceError::Driver(error) => ApplyError::Driver(error),
    }
}

// formal: no decision — Finish the measurement when there is one.
fn finish(measurement: Option<impl TransactionMeasurement>, outcome: MeasuredOutcome) {
    if let Some(measurement) = measurement {
        measurement.finish(outcome);
    }
}
