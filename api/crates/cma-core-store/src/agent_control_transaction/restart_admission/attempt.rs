//! Run one transaction that admits a Restart, or that answers a repeated request.
use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        store::{
            AgentControlStoreError, AgentRestartAcceptance, AgentRestartRequest, SandboxStoreError,
        },
        Agent, Sandbox,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Timestamp},
    error::Error,
    ClientSession,
};
use serde::de::DeserializeOwned;
use std::fmt::Display;

use super::{
    admission_capacity, admission_identity, admission_write, custody, keep_command_order, replayed,
    require_room, settle_admission, source_to_repair, AdmissionWrite, ReceiptReaders,
};
use crate::{
    agent_capacity_recovery::settlement::LiveAgents,
    agent_commands::{self, lane_records},
    agent_control_errors::{store_error, unavailable, unknown_control},
    agent_control_lineage::{
        fence::{fence_lineage, FencePurpose},
        snapshot::{load_control_snapshot, ControlSnapshot, LineageReaders},
    },
    agent_control_transaction::{
        publication::{record, SettleStopBudget},
        restart_dispatch::rules::{dispatch_end, DispatchEnd},
        restart_plan::{
            interrupted_places, interrupted_turn, plan_transition, qualify_source, RestartPlan,
        },
        ApplyError,
    },
    agent_log_segments::{
        capture::{capture_transaction, points_transaction},
        log_store::AgentLogs,
        publication::result_digest,
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
        writer_commit::PublicationInput,
        TransactionLogError,
    },
    agent_restart_receipt::{records, RecordedRestart},
    agent_restart_work::receipt_key,
    agent_stop_evidence::{rules::required_value, StopParts},
    agent_stop_runtime::repair::restore_rollback_closure,
    agent_worker_transaction::publication_apply::SettleFirstMessage,
    credit_standing::ParentCredit,
    transaction_terminal::{guarded::GuardedTerminal as _, publication::commit_transaction},
    work_publication::FenceError,
    CoreStore,
};

pub mod rules;
use rules::{refused_step, requested, Refused, RefusedStep, Requested};

/// Write the authority row of the work that runs in this transaction. The application owns its claims.
pub type FenceOrdinaryWork<S> =
    for<'a> fn(&'a S, &'a mut ClientSession) -> BoxFuture<'a, Result<(), FenceError>>;

/// What the application adds to the admission of a Restart.
pub struct AdmissionSteps<S, R> {
    pub readers: LineageReaders,
    pub receipts: ReceiptReaders,
    pub stop_parts: StopParts<R>,
    pub fence_work: FenceOrdinaryWork<S>,
    pub live_agents: LiveAgents<S>,
    pub settle_budget: SettleStopBudget<S>,
    pub settle_first_message: SettleFirstMessage<S>,
}

/// An accepted Restart, and the Sandbox whose worker has to run it.
pub type Accepted = (AgentRestartAcceptance, Option<SandboxId>);

/// An admission whose commit has no answer, and the time at which it can be read.
pub struct UnconfirmedAdmission {
    pub proposed: AgentRestartAcceptance,
    pub publication: Option<RecordedRestart>,
    pub at: Timestamp,
}

/// What one transaction made of the request.
pub enum AdmissionAttempt {
    Accepted(Box<Accepted>),
    Again,
    Unconfirmed(Box<UnconfirmedAdmission>),
}

/// The answer that waits for its commit. An acceptance that was stored before is not written again.
struct Admitted {
    accepted: Accepted,
    publication: Option<RecordedRestart>,
    written: bool,
}

/// Admit the Restart in one transaction of this session.
// formal: core — Answer after a commit, run again without one, and read back only a written admission without an answer. | MongoDB driver | A refused body is aborted before its error is judged. Without a time of the server an unknown commit stays unknown. Also decided by agent_control_transaction::restart_admission::attempt::rules::refused_step and agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_dispatch::rules::dispatch_end
pub async fn attempt<A, P, R>(
    source: (AgentLogs<'_, A, P>, &CoreStore),
    steps: &AdmissionSteps<A, R>,
    request: &AgentRestartRequest,
    credit: ParentCredit<'_, A>,
    session: &mut ClientSession,
) -> Result<AdmissionAttempt, AgentControlStoreError>
where
    A: Sync,
    P: ReadPort,
    R: Clone + DeserializeOwned,
{
    let scope = match TransactionScope::start(session).await {
        Ok(scope) => scope,
        Err(error) => return ended(unstarted(error)),
    };
    let admitted = match answer_or_admit(source, steps, request, credit, scope).await {
        Ok(admitted) => admitted,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return ended(refusal(error));
        }
    };
    let Admitted {
        accepted,
        publication,
        written,
    } = admitted;
    match dispatch_end(written, commit_transaction(session).await) {
        DispatchEnd::Recorded => Ok(AdmissionAttempt::Accepted(Box::new(accepted))),
        DispatchEnd::Again => Ok(AdmissionAttempt::Again),
        DispatchEnd::Failed(error) => Err(unavailable(error)),
        DispatchEnd::ReadBack(error) => {
            let at = required_value(session.operation_time(), unknown_control(error))?;
            let unconfirmed = UnconfirmedAdmission {
                proposed: accepted.0,
                publication,
                at,
            };
            Ok(AdmissionAttempt::Unconfirmed(Box::new(unconfirmed)))
        }
    }
}

#[doc(hidden)]
/// Name what the driver says about a transaction that did not start.
// formal: blocked — Name whether a failed start is transient. No key is taken before the first write. | MongoDB driver error labels | Decided by agent_control_transaction::restart_admission::attempt::rules::refused_step. The verifier does not see the driver error. | restart_attempt::a_transaction_that_cannot_start_writes_nothing
pub fn unstarted(error: Error) -> Refused<AgentControlStoreError, Error> {
    Refused::Driver {
        transient: is_transient(&error),
        taken: false,
        error,
    }
}

#[doc(hidden)]
/// Name what a refused transaction body says.
// formal: blocked — Keep a domain refusal, and name both facts of a driver error. | MongoDB driver error labels and codes | Decided by agent_control_transaction::restart_admission::attempt::rules::refused_step. The verifier does not see the driver error; the test names every one. | restart_attempt::every_refusal_has_its_step
pub fn refusal(error: ApplyError) -> Refused<AgentControlStoreError, Error> {
    match error {
        ApplyError::Domain(error) => Refused::Domain(error),
        ApplyError::Driver(error) => Refused::Driver {
            transient: is_transient(&error),
            taken: is_duplicate_key(&error),
            error,
        },
    }
}

// formal: core — Run a refused admission again or report it. | MongoDB driver error text | A failure keeps the text of the driver. | agent_control_transaction::restart_admission::attempt::rules::refused_step
fn ended(
    refused: Refused<AgentControlStoreError, Error>,
) -> Result<AdmissionAttempt, AgentControlStoreError> {
    match refused_step(refused) {
        RefusedStep::Again => Ok(AdmissionAttempt::Again),
        RefusedStep::Refuse(error) => Err(error),
        RefusedStep::Fail(error) => Err(unavailable(error)),
    }
}

/// Answer with the stored acceptance of this request, or write a new admission.
// formal: core — Admit only a request without a stored acceptance. | MongoDB driver and the steps of the application | The Agent and its parents are read before the acceptance. A stored acceptance is answered without a write. | agent_control_transaction::restart_admission::attempt::rules::requested
async fn answer_or_admit<A, P, R>(
    source: (AgentLogs<'_, A, P>, &CoreStore),
    steps: &AdmissionSteps<A, R>,
    request: &AgentRestartRequest,
    credit: ParentCredit<'_, A>,
    mut scope: TransactionScope<'_>,
) -> Result<Admitted, ApplyError>
where
    A: Sync,
    P: ReadPort,
    R: Clone + DeserializeOwned,
{
    let (store, core) = source;
    let (target, readers) = (&request.target, steps.readers);
    let current = load_control_snapshot(core, readers, target, scope.session(), false).await?;
    let stored = scope
        .find_one(&records(store), doc! {"_id": receipt_key(&request.claim)})
        .await
        .map_err(ApplyError::Driver)?;
    match requested(stored) {
        Requested::Repeated(row) => {
            let accepted = replayed(&request.claim, &row, &current).map_err(ApplyError::Domain)?;
            Ok(Admitted {
                accepted,
                publication: None,
                written: false,
            })
        }
        Requested::New => {
            // Only a new Restart is judged. A repeated request keeps its stored acceptance.
            check_credit(
                source.0.application,
                credit,
                &current.sandbox,
                scope.session(),
            )
            .await?;
            write_admission(source, steps, request, current, scope).await
        }
    }
}

// formal: no decision — Ask the application for the standing of the owner, and keep its refusal.
async fn check_credit<A>(
    store: &A,
    ParentCredit { preflight, check }: ParentCredit<'_, A>,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    check(store, session, sandbox, preflight)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(credit_error)
}

#[doc(hidden)]
// formal: blocked — Keep a restricted owner, and report every other refusal as unavailable. | Layer 2 store error and Rust formatting | The verifier does not see either error; the test names every one. | restart_attempt::a_restricted_owner_is_told_so
pub fn credit_error(error: SandboxStoreError) -> ApplyError {
    ApplyError::Domain(match error {
        SandboxStoreError::CreditRestricted => AgentControlStoreError::CreditRestricted,
        other => AgentControlStoreError::Unavailable(other.to_string()),
    })
}

/// Write the whole admission: the Agent with its entries, its parents and the acceptance.
// formal: no decision — Run the checked steps of an admission in their order and stop at the first refusal.
async fn write_admission<A, P, R>(
    (store, core): (AgentLogs<'_, A, P>, &CoreStore),
    steps: &AdmissionSteps<A, R>,
    request: &AgentRestartRequest,
    mut current: ControlSnapshot,
    mut scope: TransactionScope<'_>,
) -> Result<Admitted, ApplyError>
where
    A: Sync,
    P: ReadPort,
    R: Clone + DeserializeOwned,
{
    let repaired = repair_closure(core, &mut current, request, &mut scope).await?;
    let parts = steps.stop_parts;
    let (mut next, acceptance, logs) = plan(store, parts, &current, request, &mut scope).await?;
    let custody = custody(&current.row, &acceptance, &mut next)?;
    let order = command_order(core, &current.agent, &mut scope).await?;
    keep_command_order(&current.agent, order, &mut next)?;
    (steps.fence_work)(store.application, scope.session())
        .await
        .map_err(fence_error)?;
    let (sandbox, workspace) = (&current.agent.sandbox_id, &current.agent.workspace_id);
    let live = (steps.live_agents)(store.application, sandbox, workspace, &mut scope)
        .await
        .map_err(log_error)?;
    require_room(live, current.sandbox.limits.max_agents_per_workspace)?;
    let receipts = &steps.receipts;
    let AdmissionWrite { update, proof } =
        admission_write(&current, &custody, &next, &acceptance, repaired, receipts)?;
    let identity = admission_identity(&request.claim, &acceptance);
    let digest = result_digest(&acceptance)
        .map_err(store_error)
        .map_err(ApplyError::Domain)?;
    let input = PublicationInput {
        operation: &identity,
        current: &current.agent,
        next: &next,
        logs: &logs,
        capacity: admission_capacity(&logs),
        result_digest: digest,
    };
    let (budget, row) = (steps.settle_budget, &current.row);
    let (publication, session) = record((store, core), budget, scope, row, input, update).await?;
    (steps.settle_first_message)(store.application, (&current.agent, &logs), session)
        .await
        .map_err(message_error)?;
    // The fence of the parents that the creation of an Agent writes too.
    let (operation, purpose) = (&acceptance.operation_id, FencePurpose::Restart);
    fence_lineage(core, &current, operation, purpose, session).await?;
    let (source, lease) = ((store, core), (&custody, proof));
    settle_admission(source, request, lease, (&next, &acceptance), session).await?;
    Ok(Admitted {
        accepted: (acceptance, Some(current.agent.sandbox_id)),
        publication,
        written: true,
    })
}

/// Repair the closure of a later runtime in the row, before the Restart is planned on it.
// formal: core — Repair only for a source that continues a later runtime. | MongoDB driver, BSON and Serde decoder | The source is selected by source_to_repair. Another source reads and changes nothing. | agent_control_transaction::restart_admission::rules::later_source
async fn repair_closure(
    core: &CoreStore,
    current: &mut ControlSnapshot,
    request: &AgentRestartRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<bool, ApplyError> {
    let Some(source) = source_to_repair(request) else {
        return Ok(false);
    };
    let (row, agent, sandbox) = (&mut current.row, &current.agent, &current.sandbox);
    restore_rollback_closure(core, row, agent, sandbox, &source.stop, Some(scope))
        .await
        .map_err(store_error)
        .map_err(ApplyError::Domain)
}

/// Plan the Restart after reading the log entries that end an open first message.
// formal: core — Read the log only for an open first message whose turn has ended. | MongoDB driver and the log reader | The places are named by interrupted_places. The entries are read in the transaction of the admission. | agent_control_transaction::restart_plan::rules::first_message
async fn plan<A, P, R>(
    store: AgentLogs<'_, A, P>,
    parts: StopParts<R>,
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<RestartPlan, ApplyError>
where
    A: Sync,
    P: ReadPort,
    R: Clone + DeserializeOwned,
{
    let agent = &current.agent;
    let source = qualify_source(current, request, parts).map_err(ApplyError::Domain)?;
    let interrupted = match interrupted_places(agent).map_err(ApplyError::Domain)? {
        Some(places) => {
            let captured = capture_transaction(store, agent, scope)
                .await
                .map_err(log_error)?;
            let entries = points_transaction(store, &captured, &places, scope)
                .await
                .map_err(log_error)?;
            let [turn, ..] = places;
            Some(interrupted_turn(agent, turn, &entries).map_err(ApplyError::Domain)?)
        }
        None => None,
    };
    plan_transition(current, request, source, interrupted).map_err(ApplyError::Domain)
}

/// The last order of the command lane. A new command updates the Agent in the transaction of its
/// order, so the guard of the Agent makes either admission run again when they overlap.
// formal: blocked — Read the order of this Agent's lane, and report a lane that cannot be read as corruption. | MongoDB driver and BSON decoder | A missing lane has no order. The lane names its own Agent. | restart_attempt::the_order_of_the_commands_is_kept
async fn command_order(
    core: &CoreStore,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<u64>, ApplyError> {
    let id = agent.id.as_str();
    let row = scope
        .find_one(&core.command_lanes(), doc! {"_id": id})
        .await
        .map_err(ApplyError::Driver)?;
    let lane = row.map(|row| lane_records::read(&row, id)).transpose();
    Ok(lane.map_err(corrupt_lane)?.map(|lane| lane.last_order))
}

// formal: blocked — Report a damaged command lane with its text. | Rust formatting | The text of the lane is kept. | restart_attempt::the_order_of_the_commands_is_kept
fn corrupt_lane(error: impl Display) -> ApplyError {
    ApplyError::Domain(AgentControlStoreError::Corrupt(error.to_string()))
}

#[doc(hidden)]
// formal: blocked — Give a refused work claim its control error and keep the driver error. | Layer 2 store error and MongoDB driver error | The verifier does not see either error; the test names both. | restart_attempt::every_step_keeps_the_category_of_its_error
pub fn fence_error(error: FenceError) -> ApplyError {
    match error {
        FenceError::Domain(error) => ApplyError::Domain(store_error(error)),
        FenceError::Driver(error) => ApplyError::Driver(error),
    }
}

#[doc(hidden)]
// formal: blocked — Give a refused log its control error and keep the driver error. | Layer 2 store error and MongoDB driver error | The verifier does not see either error; the test names both. | restart_attempt::every_step_keeps_the_category_of_its_error
pub fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Domain(error) => ApplyError::Domain(store_error(error)),
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
    }
}

#[doc(hidden)]
// formal: blocked — Report a first message that cannot be settled as an unsettled turn, and keep the driver error. | Layer 2 command error and MongoDB driver error | The verifier does not see either error; the test names both. | restart_attempt::every_step_keeps_the_category_of_its_error
pub fn message_error(error: agent_commands::ApplyError) -> ApplyError {
    match error {
        agent_commands::ApplyError::Domain(_) => {
            ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled)
        }
        agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}
