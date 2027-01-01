//! Acquire the admitted Sandbox lease and confirm its selected dispatch.

use std::future::Future;

use cma_operation_runner::fenced_timeout::retire_sandbox_rules::retirement_progress;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, Outcome};
use cma_sandbox_domain::placement::{DuePage, ScopedCursor, WorkScope};
use tokio::time::Instant;

use crate::retirement_rules::{retired_purge_time, RetirementPublication};
use crate::scoped_sandbox_dispatch_rules::publication_signed_millis;

use super::receiver_acquisition::{
    confirm_receiver_dispatch, finish_receiver_qualification, select_receiver_dispatch,
};
use super::receiver_acquisition_rules::{
    due_page_revision_current, scoped_claim_action, scoped_execution_counted,
    scoped_maintenance_step, scoped_sweep_page, scoped_sweep_step, sealed_retirement_policy_needed,
    sweep_handlers_registered, ObservedProviderEntry, ReceiverDispatch, ReceiverDispatchSource,
    ScopedClaimAction,
};

pub enum ScopedSweepResult<Error> {
    Interrupted(Result<usize, Error>),
    Finished {
        completed: usize,
        first_error: Option<Error>,
    },
}

// formal: blocked — Load the current retention policy only for a nonempty page and settle the discovered rows in order. | Store and policy futures | sealed_retirement_policy_needed, retired_purge_time, retirement_progress | receiver_incarnation::sealed_retirement_runs_only_the_current_page_with_its_policy
pub async fn drain_sealed_retirements<Row, Policy: Copy, Error, Attempt>(
    rows: Vec<Row>,
    policy: impl Future<Output = Result<Policy, Error>>,
    mut attempt: impl FnMut(Row, Policy) -> Attempt,
) -> Result<usize, Error>
where
    Attempt: Future<Output = Result<Option<RetirementPublication>, Error>>,
{
    if !sealed_retirement_policy_needed(rows.len()) {
        return Ok(0);
    }
    let policy = policy.await?;
    let mut completed = 0;
    let mut first_error = None;
    for row in rows {
        let publication = attempt(row, policy)
            .await
            .map(|result| result.and_then(retired_purge_time));
        let (count, error) = retirement_progress(first_error, publication);
        completed += count;
        first_error = error;
    }
    first_error.map_or(Ok(completed), Err)
}

// formal: blocked — Run all three original maintenance passes after discovery, retaining the first error. | retirement, purge and credential futures | scoped_maintenance_step | receiver_incarnation::scoped_maintenance_keeps_the_first_error_and_effect_order
pub async fn finish_scoped_sweep<Error>(
    mut completed: usize,
    mut first_error: Option<Error>,
    retirement: impl Future<Output = Result<usize, Error>>,
    purge: impl Future<Output = Result<usize, Error>>,
    credentials: impl Future<Output = Result<usize, Error>>,
) -> Result<usize, Error> {
    let mut record = |outcome| {
        let (count, error) = scoped_maintenance_step(first_error.take(), outcome);
        completed += count;
        first_error = error;
    };
    record(retirement.await);
    record(purge.await);
    record(credentials.await);
    first_error.map_or(Ok(completed), Err)
}

// formal: blocked — Scan in discovery order within the four-page budget, retaining the first error on interruption. | Store page reads and candidate futures | scoped_sweep_page, scoped_sweep_step | receiver_incarnation::scoped_sweep_follows_placement_and_page_stop_order
pub async fn drive_scoped_sweep<Id, Key, Error, Read, Run>(
    mut read: impl FnMut() -> Read,
    mut run: impl FnMut(cma_sandbox_domain::placement::ScopedCandidate<Id>) -> Run,
) -> ScopedSweepResult<Error>
where
    Read: Future<Output = Result<Option<DuePage<Id, Key>>, Error>>,
    Run: Future<Output = Option<Result<bool, Error>>>,
{
    let mut completed = 0;
    let mut first_error = None;
    let mut index = 0;
    let mut has_next = false;
    while scoped_sweep_page(index, has_next) {
        let page = match read().await {
            Ok(Some(page)) => page,
            Ok(None) => break,
            Err(error) => {
                (_, first_error) = scoped_sweep_step(first_error, Err(error));
                break;
            }
        };
        has_next = page.next.is_some();
        for candidate in page.candidates {
            let Some(result) = run(candidate).await else {
                return ScopedSweepResult::Interrupted(first_error.map_or(Ok(completed), Err));
            };
            let (count, error) = scoped_sweep_step(first_error, result);
            completed += count;
            first_error = error;
        }
        index += 1;
    }
    ScopedSweepResult::Finished {
        completed,
        first_error,
    }
}

// formal: blocked — Read time and registered handlers only with a live scope, preserving the original order of errors. | routing and wall-clock observations | publication_signed_millis, sweep_handlers_registered | receiver_incarnation::sweep_entry_observes_scope_time_and_handlers_in_order
pub fn prepare_sweep_entry<Scope, Error>(
    scope: Option<Scope>,
    elapsed_ms: impl FnOnce() -> Option<u128>,
    handlers: impl FnOnce() -> (bool, bool, bool),
    invalid_time: Error,
    unregistered: Error,
) -> Result<Option<(Scope, i64)>, Error> {
    let Some(scope) = scope else {
        return Ok(None);
    };
    let millis = publication_signed_millis(elapsed_ms()).ok_or(invalid_time)?;
    let (operations, retirements, credentials) = handlers();
    if !sweep_handlers_registered(operations, retirements, credentials) {
        return Err(unregistered);
    }
    Ok(Some((scope, millis)))
}

// formal: blocked — Sample placement only for the exact claim before resolving its scoped action. | live routing | scoped_claim_action | receiver_incarnation::scoped_claim_checks_identity_before_placement_and_pin
pub fn observe_scoped_claim(
    claim: &OperationContext,
    sandbox: &str,
    member: &str,
    expected: Option<&str>,
    placement: impl FnOnce() -> bool,
) -> ScopedClaimAction {
    let observed = claim.receiver_claim();
    match scoped_claim_action(observed, sandbox, member, expected, None) {
        ScopedClaimAction::ObservePlacement => {
            scoped_claim_action(observed, sandbox, member, expected, Some(placement()))
        }
        action => action,
    }
}

// formal: blocked — Read with the original cursor only for a current scope and advance only after a fresh current revision. | Store future and live routing | due_page_revision_current, accepts_cursor | receiver_incarnation::due_page_keeps_the_cursor_until_matching_readback
pub async fn read_scoped_due_page<'scope, Id, Key: Clone, Error, Read>(
    scope: Option<&'scope WorkScope<'scope>>,
    revision: u64,
    cursor: &mut Option<ScopedCursor<Key>>,
    read: impl FnOnce(&'scope WorkScope<'scope>, Option<ScopedCursor<Key>>) -> Read,
    current_revision: impl FnOnce() -> Option<u64>,
) -> Result<Option<DuePage<Id, Key>>, Error>
where
    Read: Future<Output = Result<DuePage<Id, Key>, Error>>,
{
    if !due_page_revision_current(revision, scope.map(|scope| scope.placement_revision)) {
        return Ok(None);
    }
    let Some(scope) = scope else {
        return Ok(None);
    };
    let after = cursor
        .as_ref()
        .filter(|cursor| scope.accepts_cursor(cursor))
        .map(|cursor| ScopedCursor {
            placement_revision: cursor.placement_revision,
            after: cursor.after.clone(),
        });
    let page = read(scope, after).await?;
    if !due_page_revision_current(revision, current_revision()) {
        return Ok(None);
    }
    *cursor = page.next.as_ref().map(|next| ScopedCursor {
        placement_revision: next.placement_revision,
        after: next.after.clone(),
    });
    Ok(Some(page))
}

// formal: blocked — Finish execution before releasing a superseded or failed claim and retain the original error. | Store and provider futures | scoped_execution_counted | receiver_incarnation::scoped_execution_releases_only_lost_or_failed_claims
pub async fn settle_scoped_execution<Error>(
    execute: impl Future<Output = Result<Outcome, Error>>,
    release: impl Future<Output = ()>,
) -> Result<bool, Error> {
    match execute.await {
        Ok(outcome) if scoped_execution_counted(outcome) => Ok(true),
        Ok(_) => {
            release.await;
            Ok(false)
        }
        Err(error) => {
            release.await;
            Err(error)
        }
    }
}

/// A selected worker lease with the original phase used by its Store calls.
pub struct AcquiredWorkerLease<Phase> {
    pub claim: OperationContext,
    pub clock: Option<(i64, Instant)>,
    pub phase: Phase,
}

// formal: blocked — Observe admission, acquire its lease, then finish qualification using the final claim for displacement. | Store, provider and routing futures | receiver_candidate_scoped, worker_lease_acquisition, receiver_qualification_displaced | receiver_incarnation::acquisition_keeps_the_selected_phase_and_final_claim
pub async fn drive_receiver_acquisition<Phase, Claim, Error, Acquire, Qualify, Displace>(
    observation: impl Future<Output = Result<Option<(OperationContext, (i64, Instant))>, Error>>,
    acquire: impl FnOnce(OperationContext, (i64, Instant)) -> Acquire,
    qualify: impl FnOnce(AcquiredWorkerLease<Phase>) -> Qualify,
    displace: impl FnOnce(OperationContext) -> Displace,
) -> Result<Option<Claim>, Error>
where
    Acquire: Future<Output = Result<Option<AcquiredWorkerLease<Phase>>, Error>>,
    Qualify: Future<Output = (OperationContext, Result<Option<Claim>, Error>)>,
    Displace: Future<Output = ()>,
{
    let Some((incumbent, sample)) = observation.await? else {
        return Ok(None);
    };
    let Some(lease) = acquire(incumbent, sample).await? else {
        return Ok(None);
    };
    let (claim, qualified) = qualify(lease).await;
    finish_receiver_qualification(qualified, async move { displace(claim).await }).await
}

/// The exact claim and clock observed when a receiver challenge finishes.
pub struct ReceiverChallengeResult<Proof, Receiver, Error> {
    pub claim: OperationContext,
    pub clock: Option<(i64, Instant)>,
    pub result: Result<Option<ReceiverDispatchSource<Instant, Proof, Receiver>>, Error>,
}

// formal: blocked — Adopt the exact challenged claim and clock, then confirm the selected provider or receiver dispatch. | Store and receiver futures and live routing | provider_dispatch_source, receiver_dispatch, receiver_claim_gate | receiver_incarnation::receiver_entry_confirms_the_exact_selected_dispatch
pub async fn confirm_receiver_entry<Proof, Receiver, Error, Challenge, Confirm>(
    claim: &mut OperationContext,
    clock: &mut Option<(i64, Instant)>,
    entry: ObservedProviderEntry<Instant, Proof>,
    challenge: impl FnOnce(OperationContext, Option<(i64, Instant)>) -> Challenge,
    confirm: impl FnOnce(OperationContext) -> Confirm,
    placement: impl FnOnce() -> bool,
) -> Result<Option<ReceiverDispatch<Instant, Proof, Receiver>>, Error>
where
    Challenge: Future<Output = ReceiverChallengeResult<Proof, Receiver, Error>>,
    Confirm: Future<Output = Result<Confirmed<()>, Error>>,
{
    let Some(source) = select_receiver_dispatch(entry, async {
        let observed = challenge(claim.clone(), *clock).await;
        *claim = observed.claim;
        *clock = observed.clock;
        observed.result
    })
    .await?
    else {
        return Ok(None);
    };
    confirm_receiver_dispatch(
        claim,
        source,
        async { confirm(claim.clone()).await },
        placement,
    )
    .await
}
