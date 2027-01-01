//! Qualify a provider Home observation against its durable preimage.
use std::{cmp::Ordering, future::Future};

use cma_types::content_digest::order::compare;
use layer2_core::sandbox::{Sandbox, SandboxHome};

use crate::sandbox::reconciliation_checkpoint::prove_less_order;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_spec.rs");

// Admitting an early Agent advances the parent's activity timestamps and revision.
// Reuse this provider result only when the rest of its preimage is unchanged.
// formal: core — Normalize only activity metadata and the previous Home before qualifying the provider observation | worker::home::home_observation_matches
pub fn retain_home_observation(
    mut observed: Sandbox,
    previous: Option<Box<SandboxHome>>,
    mut current: Sandbox,
) -> Option<Sandbox> {
    let observed_revision = observed.revision;
    let home = std::mem::replace(&mut observed.lifecycle.home, previous);
    observed.revision = current.revision;
    observed.updated_at.clone_from(&current.updated_at);
    let observed_activity =
        std::mem::replace(&mut observed.last_activity_at, current.last_activity_at.clone());
    if !home_observation_matches(
        observed_revision,
        current.revision,
        observed_activity.as_bytes(),
        current.last_activity_at.as_bytes(),
        &observed,
        &current,
        PartialEq::eq,
    ) {
        return None;
    }
    current.lifecycle.home = home;
    Some(current)
}

// Rule — A provider Home observation survives a nondecreasing activity revision only when its remaining preimage is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(
    result =>
    requires current_revision >= observed_revision && !lex_less(current_activity@, observed_activity@)
        ==> cold_home_equality_answers_once(equal, normalized, readback),
    ensures home_observation_rule(observed_revision, current_revision, observed_activity, current_activity, normalized, readback, result),
))]
pub fn home_observation_matches<'a, Parent, Equal>(
    observed_revision: u64,
    current_revision: u64,
    observed_activity: &[u8],
    current_activity: &[u8],
    normalized: &'a Parent,
    readback: &'a Parent,
    equal: Equal,
) -> bool
where
    Equal: FnOnce(&'a Parent, &'a Parent) -> bool,
{
    if current_revision < observed_revision {
        return false;
    }
    let order = compare(current_activity, observed_activity);
    prove_less_order!(current_activity, observed_activity, order);
    !matches!(order, Ordering::Less) && equal(normalized, readback)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeJournal {
    Journaled,
    Plain,
    ObserveCapability,
}

// Rule — The persisted journal wins, a Home without that marker is plain, and only an unassigned Home observes capability.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cold_home_journal_rule(has_journal, has_home, route)))]
pub fn cold_home_journal(has_journal: bool, has_home: bool) -> ColdHomeJournal {
    if has_journal {
        ColdHomeJournal::Journaled
    } else if has_home {
        ColdHomeJournal::Plain
    } else {
        ColdHomeJournal::ObserveCapability
    }
}

// formal: blocked — Preview the reservation only on the capability path and keep the exact preview for either capability answer. | Adapter future | cold_home_journal | home_worker::cold_home_journal_previews_only_unassigned_homes
pub async fn select_cold_home_journal<Reservation, Error>(
    has_journal: bool,
    has_home: bool,
    preview: impl Future<Output = Result<(Reservation, bool), Error>>,
) -> Result<(bool, Option<Reservation>), Error> {
    match cold_home_journal(has_journal, has_home) {
        ColdHomeJournal::Journaled => Ok((true, None)),
        ColdHomeJournal::Plain => Ok((false, None)),
        ColdHomeJournal::ObserveCapability => {
            let (reservation, supported) = preview.await?;
            Ok((supported, Some(reservation)))
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeWrite {
    Applied,
    StaleFence,
    Superseded,
    StoreError,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeWriteRefusal {
    CustodyLost,
    Retry,
}

// Rule — Absent journal admission and fenced refusals select plain confirmation; journal apply keeps the journal and a Store error retries.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cold_home_begin_result_rule(observed, route)))]
pub fn cold_home_begin_result(observed: Option<ColdHomeWrite>) -> Result<bool, ColdHomeWriteRefusal> {
    match observed {
        Some(ColdHomeWrite::Applied) => Ok(true),
        None | Some(ColdHomeWrite::StaleFence | ColdHomeWrite::Superseded) => Ok(false),
        Some(ColdHomeWrite::StoreError) => Err(ColdHomeWriteRefusal::Retry),
    }
}

// Rule — Plain dispatch and progress need applied writes; a stale fence loses custody while other refusals retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_home_publish_result_rule(observed, result)))]
pub fn cold_home_publish_result(observed: ColdHomeWrite) -> Result<(), ColdHomeWriteRefusal> {
    match observed {
        ColdHomeWrite::Applied => Ok(()),
        ColdHomeWrite::StaleFence => Err(ColdHomeWriteRefusal::CustodyLost),
        ColdHomeWrite::Superseded | ColdHomeWrite::StoreError => Err(ColdHomeWriteRefusal::Retry),
    }
}

// formal: blocked — Observe journal admission only for the chosen route, then confirm plain dispatch only if needed. | Store futures | cold_home_begin_result, cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
pub async fn confirm_cold_home_dispatch(
    try_journal: bool,
    begin: impl Future<Output = ColdHomeWrite>,
    confirm_plain: impl Future<Output = ColdHomeWrite>,
) -> Result<bool, ColdHomeWriteRefusal> {
    let observed = if try_journal { Some(begin.await) } else { None };
    let journaled = cold_home_begin_result(observed)?;
    if !journaled {
        cold_home_publish_result(confirm_plain.await)?;
    }
    Ok(journaled)
}

// Rule — Only a Sandbox without a runtime enters cold Home allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(enter => ensures cold_home_entry_rule(runtime, enter)))]
pub fn cold_home_entry<Runtime>(runtime: Option<&Runtime>) -> bool {
    runtime.is_none()
}

// Rule — Only the supplied release can authorize a release-bound progress write.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures cold_home_progress_release_rule(release, selected)))]
pub fn cold_home_progress_release<Release>(release: Option<&Release>) -> Option<&Release> {
    release
}

// formal: blocked — Write with the original release when supplied and classify the resulting publication. | Store futures | cold_home_progress_release, cold_home_publish_result | home_worker::cold_home_progress_uses_only_the_supplied_release
pub async fn write_cold_home_progress<'a, Release, Bound>(
    release: Option<&'a Release>,
    plain: impl Future<Output = ColdHomeWrite>,
    against_release: impl FnOnce(&'a Release) -> Bound,
) -> Result<(), ColdHomeWriteRefusal>
where
    Bound: Future<Output = ColdHomeWrite>,
{
    let observed = match cold_home_progress_release(release) {
        Some(release) => against_release(release).await,
        None => plain.await,
    };
    cold_home_publish_result(observed)
}

// Rule — A recheck uses the earlier deadline, permits zero remaining time, and caps positive overflow at i64::MAX.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining => ensures cold_home_recheck_budget_rule(lease_until, deadline, now, remaining)))]
pub fn cold_home_recheck_budget(lease_until: i64, deadline: i64, now: i64) -> Option<u64> {
    let bound = if lease_until <= deadline { lease_until } else { deadline };
    let remaining = bound as i128 - now as i128;
    if remaining < 0 {
        None
    } else if remaining > i64::MAX as i128 {
        Some(i64::MAX as u64)
    } else {
        Some(remaining as u64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeStoreDispatch<Ack> {
    First,
    Observe,
    Accepted(Ack),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeReceiptAction<Ack> {
    FinishOriginal,
    ReadObserved,
    KeepAccepted(Ack),
}

// Rule — Only First may finish preparation, Observe may only read the observation, and Accepted keeps its exact acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures cold_home_receipt_action_rule(dispatch, action)))]
pub fn cold_home_receipt_action<Ack>(dispatch: ColdHomeStoreDispatch<Ack>) -> ColdHomeReceiptAction<Ack> {
    match dispatch {
        ColdHomeStoreDispatch::First => ColdHomeReceiptAction::FinishOriginal,
        ColdHomeStoreDispatch::Observe => ColdHomeReceiptAction::ReadObserved,
        ColdHomeStoreDispatch::Accepted(ack) => ColdHomeReceiptAction::KeepAccepted(ack),
    }
}

// Rule — An accepted Home needs a provider check unless the exact typed comparison matches the observed receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(verify =>
    requires observed matches Some(receipt) ==> cold_home_equality_answers_once(equal, receipt, accepted),
    ensures accepted_home_needs_provider_check_rule(observed, accepted, verify),
))]
pub fn accepted_home_needs_provider_check<'a, Receipt, Equal>(
    observed: Option<&'a Receipt>,
    accepted: &'a Receipt,
    equal: Equal,
) -> bool
where
    Equal: FnOnce(&'a Receipt, &'a Receipt) -> bool,
{
    match observed {
        Some(receipt) => !equal(receipt, accepted),
        None => true,
    }
}

// Rule — A progress write keeps the lexical maximum of the previous stamp and the clock sample.
#[cfg_attr(verus_keep_ghost, verus_spec(use_sample => ensures cold_home_progress_timestamp_rule(previous_order, use_sample)))]
pub fn cold_home_progress_timestamp(previous_order: Ordering) -> bool {
    !matches!(previous_order, Ordering::Greater)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeExecution<Execution> {
    Keep,
    Defer(Execution),
    Persist(Execution),
}

// Rule — Keep pinned execution. Otherwise install the exact configured value and persist it now only with an existing Home.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures cold_home_execution_rule(current, has_home, configured, action)))]
pub fn cold_home_execution<Execution>(
    current: Option<&Execution>,
    has_home: bool,
    configured: Execution,
) -> ColdHomeExecution<Execution> {
    match current {
        Some(_) => ColdHomeExecution::Keep,
        None if has_home => ColdHomeExecution::Persist(configured),
        None => ColdHomeExecution::Defer(configured),
    }
}

// Rule — Use the exact configured Warm Pool only when no canary is selected.
#[cfg_attr(verus_keep_ghost, verus_spec(pool => ensures cold_home_warm_pool_rule(configured, has_canary, pool)))]
pub fn cold_home_warm_pool<Pool>(configured: Option<&Pool>, has_canary: bool) -> Option<&Pool> {
    if has_canary {
        None
    } else {
        configured
    }
}

// Rule — Read durable Warm Pool recovery only after the first attempt or the originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(recover => ensures cold_home_recover_pool_rule(attempt, fence, origin, recover)))]
pub fn cold_home_recover_pool(attempt: u32, fence: u64, origin: u64) -> bool {
    attempt > 1 || fence > origin
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeReleaseStage {
    WarmAdoption { has_guarded_pool: bool },
    ReservedHome { has_canary: bool },
}

// Rule — Fence a fresh Warm Pool adoption or non-canary reservation against its exact required release.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures cold_home_release_guard_rule(source, release, required, stage, selected)))]
pub fn cold_home_release_guard<'a, Source, Release>(
    source: Option<&'a Source>,
    release: Option<&'a Release>,
    required: bool,
    stage: ColdHomeReleaseStage,
) -> Option<(&'a Source, &'a Release)> {
    let bypass = match stage {
        ColdHomeReleaseStage::WarmAdoption { has_guarded_pool } => has_guarded_pool,
        ColdHomeReleaseStage::ReservedHome { has_canary } => has_canary,
    };
    match (source, release) {
        (Some(source), Some(release)) if required && !bypass => Some((source, release)),
        _ => None,
    }
}

// Rule — Select the Machine lane only for the exact released machine image.
#[cfg_attr(verus_keep_ghost, verus_spec(machine_lane => ensures cold_home_machine_lane_rule(machine, image, machine_lane)))]
pub fn cold_home_machine_lane(machine: Option<&str>, image: &str) -> bool {
    match machine {
        Some(released) => released == image,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomePoolSelection<Pool> {
    Guarded(Pool),
    Matching,
}

// Rule — Carry the exact guarded pool into direct adoption and use matching-pool adoption only without a guard.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures cold_home_guarded_pool_rule(guarded, selected)))]
pub fn cold_home_guarded_pool<Pool>(guarded: Option<Pool>) -> ColdHomePoolSelection<Pool> {
    match guarded {
        Some(pool) => ColdHomePoolSelection::Guarded(pool),
        None => ColdHomePoolSelection::Matching,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomePoolReadback<Detached, Pool> {
    Detached(Detached),
    Guarded(Pool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomePoolRecovery<Detached, Pool> {
    Detached(Detached),
    Adopt(Option<Pool>),
}

// Rule — A detached receipt closes recovery; otherwise retain the exact guarded pool or allow a fresh adoption.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cold_home_pool_recovery_rule(observed, route)))]
pub fn cold_home_pool_recovery<Detached, Pool>(
    observed: Option<ColdHomePoolReadback<Detached, Pool>>,
) -> ColdHomePoolRecovery<Detached, Pool> {
    match observed {
        Some(ColdHomePoolReadback::Detached(detached)) => ColdHomePoolRecovery::Detached(detached),
        Some(ColdHomePoolReadback::Guarded(pool)) => ColdHomePoolRecovery::Adopt(Some(pool)),
        None => ColdHomePoolRecovery::Adopt(None),
    }
}

// Rule — Permit original Home dispatch only when the selected provider accepts its stored scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_home_scope_result_rule(observed, result)))]
pub fn cold_home_scope_result(observed: Option<bool>) -> Result<(), ColdHomeRuntimeRefusal> {
    if observed == Some(true) {
        Ok(())
    } else {
        Err(ColdHomeRuntimeRefusal::Fatal)
    }
}

// Rule — An unadopted Warm Pool attempt may fall back only after a successful read confirms no Create claim.
#[cfg_attr(verus_keep_ghost, verus_spec(fallback => ensures cold_home_pool_fallback_rule(claim, fallback)))]
pub fn cold_home_pool_fallback<E>(claim: Result<bool, E>) -> Result<(), ColdHomeWriteRefusal> {
    match claim {
        Ok(false) => Ok(()),
        Ok(true) | Err(_) => Err(ColdHomeWriteRefusal::Retry),
    }
}

// Rule — Carry the exact image or boot evidence, refusing absence before its next effect.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures cold_home_runtime_evidence_rule(evidence, selected)))]
pub fn cold_home_runtime_evidence<T>(evidence: Option<T>) -> Result<T, ColdHomeRuntimeRefusal> {
    match evidence {
        Some(original) => Ok(original),
        None => Err(ColdHomeRuntimeRefusal::Fatal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeRuntimeRefusal {
    Fatal,
    Retry,
    Publish(ColdHomeWriteRefusal),
}

// Rule — Carry the original funding cutoff and distinguish the original retryable and fatal refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures cold_home_runtime_funding_rule(funding, selected)))]
pub fn cold_home_runtime_funding(
    funding: Result<Option<u64>, bool>,
) -> Result<Option<u64>, ColdHomeRuntimeRefusal> {
    match funding {
        Ok(cutoff) => Ok(cutoff),
        Err(true) => Err(ColdHomeRuntimeRefusal::Retry),
        Err(false) => Err(ColdHomeRuntimeRefusal::Fatal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeRuntimeDispatch {
    Journaled,
    Plain,
}

// Rule — Confirm runtime dispatch on the same journal or plain path that admitted Home.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cold_home_runtime_dispatch_rule(journaled, route)))]
pub fn cold_home_runtime_dispatch(journaled: bool) -> ColdHomeRuntimeDispatch {
    if journaled {
        ColdHomeRuntimeDispatch::Journaled
    } else {
        ColdHomeRuntimeDispatch::Plain
    }
}

// formal: blocked — Require the original image, observe the original funding, then confirm only the admitted dispatch. | funding and Store futures | cold_home_runtime_evidence, cold_home_runtime_funding, cold_home_runtime_dispatch, cold_home_publish_result | home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
pub async fn prepare_cold_home_runtime<Image>(
    image: Option<Image>,
    journaled: bool,
    funding: impl Future<Output = Result<Option<u64>, bool>>,
    journal: impl Future<Output = ColdHomeWrite>,
    plain: impl Future<Output = ColdHomeWrite>,
) -> Result<(Image, Option<u64>), ColdHomeRuntimeRefusal> {
    let image = cold_home_runtime_evidence(image)?;
    let funded_until = cold_home_runtime_funding(funding.await)?;
    let write = match cold_home_runtime_dispatch(journaled) {
        ColdHomeRuntimeDispatch::Journaled => journal.await,
        ColdHomeRuntimeDispatch::Plain => plain.await,
    };
    cold_home_publish_result(write).map_err(ColdHomeRuntimeRefusal::Publish)?;
    Ok((image, funded_until))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ColdHomePreparation<'a, Scope> {
    pub has_pool: bool,
    pub has_receipt: bool,
    pub released: bool,
    pub scope: Option<&'a Scope>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeNext<'a, Scope> {
    Advance,
    PrepareOriginal(&'a Scope),
    MissingScope,
}

// Rule — Prepare the exact original scope only for a persisted, unprepared and unreleased Home.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures cold_home_next_rule(home, next)))]
pub fn cold_home_next<Scope>(home: Option<ColdHomePreparation<'_, Scope>>) -> ColdHomeNext<'_, Scope> {
    match home {
        Some(home) if !home.has_pool && !home.has_receipt && !home.released => {
            match home.scope {
                Some(scope) => ColdHomeNext::PrepareOriginal(scope),
                None => ColdHomeNext::MissingScope,
            }
        }
        _ => ColdHomeNext::Advance,
    }
}

// Rule — Retry on an existing runtime or different typed Home, and use only the readback's own lease.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    requires !has_runtime ==> cold_home_equality_answers_once(equal, observed, expected),
    ensures cold_home_recheck_lease_rule(has_runtime, observed, expected, lease, selected),
))]
pub fn cold_home_recheck_lease<'a, 'home, Home, Lease, Equal>(
    has_runtime: bool,
    observed: &'home Home,
    expected: &'home Home,
    lease: Option<&'a Lease>,
    equal: Equal,
) -> Result<&'a Lease, ColdHomeWriteRefusal>
where
    Equal: FnOnce(&'home Home, &'home Home) -> bool,
{
    if has_runtime || !equal(observed, expected) {
        return Err(ColdHomeWriteRefusal::Retry);
    }
    match lease {
        Some(lease) => Ok(lease),
        None => Err(ColdHomeWriteRefusal::CustodyLost),
    }
}

// Rule — Keep the exact executing Create readback, distinguishing lost custody from a Store error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_home_readback_rule(readback, result)))]
pub fn cold_home_readback<Parent, Error>(
    readback: Result<Option<Parent>, Error>,
) -> Result<Parent, ColdHomeWriteRefusal> {
    match readback {
        Ok(Some(parent)) => Ok(parent),
        Ok(None) => Err(ColdHomeWriteRefusal::CustodyLost),
        Err(_) => Err(ColdHomeWriteRefusal::Retry),
    }
}

// Rule — Only a Sandbox without a persisted Home needs a new reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(reserve => ensures cold_home_needs_reservation_rule(existing, reserve)))]
pub fn cold_home_needs_reservation<Home>(existing: Option<&Home>) -> bool {
    existing.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeReservation<Reservation> {
    Keep(Reservation),
    Read,
}

// Rule — Reuse the exact previewed reservation; read again only without that preview.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures cold_home_reservation_rule(preview, action)))]
pub fn cold_home_reservation<Reservation>(
    preview: Option<Reservation>,
) -> ColdHomeReservation<Reservation> {
    match preview {
        Some(original) => ColdHomeReservation::Keep(original),
        None => ColdHomeReservation::Read,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeAdoption<Authority> {
    Publish(Authority),
    ReadClaim,
}

// Rule — Publish the original adopted authority or check for an outstanding claim when adoption returned none.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures cold_home_adoption_rule(observed, action)))]
pub fn cold_home_adoption<Authority>(observed: Option<Authority>) -> ColdHomeAdoption<Authority> {
    match observed {
        Some(original) => ColdHomeAdoption::Publish(original),
        None => ColdHomeAdoption::ReadClaim,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeAdvance<Home> {
    Finished,
    PublishPending(Home),
    PublishBound(Home),
}

// Rule — Publish each original Home update, and finish after publication only when that update carries a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures cold_home_advance_rule(observed, action)))]
pub fn cold_home_advance<Home>(observed: Option<(Home, bool)>) -> ColdHomeAdvance<Home> {
    match observed {
        None => ColdHomeAdvance::Finished,
        Some((home, false)) => ColdHomeAdvance::PublishPending(home),
        Some((home, true)) => ColdHomeAdvance::PublishBound(home),
    }
}
