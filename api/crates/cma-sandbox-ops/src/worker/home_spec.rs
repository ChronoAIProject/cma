use cma_types::content_digest::order::lex_less;

verus! {
pub open spec fn home_observation_rule<Parent>(
    observed_revision: u64, current_revision: u64,
    observed_activity: &[u8], current_activity: &[u8],
    normalized: &Parent, readback: &Parent, result: bool,
) -> bool {
    result <==> current_revision >= observed_revision
        && !lex_less(current_activity@, observed_activity@)
        && normalized == readback
}

pub open spec fn cold_home_journal_rule(
    has_journal: bool, has_home: bool, route: ColdHomeJournal,
) -> bool {
    match route {
        ColdHomeJournal::Journaled => has_journal,
        ColdHomeJournal::Plain => has_home && !has_journal,
        ColdHomeJournal::ObserveCapability => !(has_journal || has_home),
    }
}

pub open spec fn cold_home_begin_result_rule(
    observed: Option<ColdHomeWrite>, route: Result<bool, ColdHomeWriteRefusal>,
) -> bool {
    &&& (route == Ok(true) <==> observed == Some(ColdHomeWrite::Applied))
    &&& (route is Err <==> observed == Some(ColdHomeWrite::StoreError))
    &&& (route == Err(ColdHomeWriteRefusal::Retry) <==> observed == Some(ColdHomeWrite::StoreError))
    &&& (route == Ok(false) <==> (observed is None
        || observed == Some(ColdHomeWrite::StaleFence)
        || observed == Some(ColdHomeWrite::Superseded)))
}

pub open spec fn cold_home_publish_result_rule(
    observed: ColdHomeWrite, result: Result<(), ColdHomeWriteRefusal>,
) -> bool {
    &&& (result == Ok(()) <==> observed is Applied)
    &&& (result == Err(ColdHomeWriteRefusal::CustodyLost) <==> observed is StaleFence)
    &&& ((observed is Superseded || observed is StoreError) ==> result == Err(ColdHomeWriteRefusal::Retry))
}

pub open spec fn cold_home_entry_rule<Runtime>(runtime: Option<&Runtime>, enter: bool) -> bool {
    enter <==> runtime is None
}

pub open spec fn cold_home_progress_release_rule<Release>(
    release: Option<&Release>, selected: Option<&Release>,
) -> bool {
    &&& (selected is None <==> release is None)
    &&& (release matches Some(supplied) ==> selected == Some(supplied))
}

pub open spec fn cold_home_recheck_budget_rule(
    lease_until: i64, deadline: i64, now: i64, remaining: Option<u64>,
) -> bool {
    let bound = if lease_until <= deadline { lease_until as int } else { deadline as int };
    let distance = bound - now as int;
    &&& (remaining is None <==> now > lease_until || now > deadline)
    &&& (remaining matches Some(ms) ==> ms as int <= i64::MAX as int
        && ms as int <= distance && (ms as int == distance || ms == i64::MAX as u64))
}

pub open spec fn cold_home_receipt_action_rule<Ack>(
    dispatch: ColdHomeStoreDispatch<Ack>, action: ColdHomeReceiptAction<Ack>,
) -> bool {
    &&& (action is FinishOriginal <==> dispatch is First)
    &&& (action is ReadObserved <==> dispatch is Observe)
    &&& (dispatch matches ColdHomeStoreDispatch::Accepted(ack) ==>
        action == ColdHomeReceiptAction::KeepAccepted(ack))
}

#[verifier::prophetic]
pub open spec fn cold_home_equality_answers_once<'a, T, Equal: FnOnce(&'a T, &'a T) -> bool>(
    equal: Equal, left: &'a T, right: &'a T,
) -> bool {
    &&& equal.requires((left, right))
    &&& forall |same: bool| #[trigger] equal.ensures((left, right), same) ==> same == (left == right)
}

pub open spec fn accepted_home_needs_provider_check_rule<Receipt>(
    observed: Option<&Receipt>, accepted: &Receipt, verify: bool,
) -> bool {
    &&& (observed is None ==> verify)
    &&& (observed matches Some(receipt) ==> (verify <==> receipt != accepted))
}

pub open spec fn cold_home_progress_timestamp_rule(previous_order: Ordering, use_sample: bool) -> bool {
    &&& ((previous_order is Less || previous_order is Equal) ==> use_sample)
    &&& (previous_order is Greater ==> !use_sample)
}

pub open spec fn cold_home_execution_rule<Execution>(
    current: Option<&Execution>, has_home: bool, configured: Execution,
    action: ColdHomeExecution<Execution>,
) -> bool {
    &&& (action is Keep <==> current.is_some())
    &&& (action == ColdHomeExecution::Persist(configured) <==> current.is_none() && has_home)
    &&& (action == ColdHomeExecution::Defer(configured) <==> current.is_none() && !has_home)
}

pub open spec fn cold_home_warm_pool_rule<Pool>(
    configured: Option<&Pool>, has_canary: bool, pool: Option<&Pool>,
) -> bool {
    &&& (has_canary ==> pool is None)
    &&& (!has_canary ==> pool == configured)
}

pub open spec fn cold_home_recover_pool_rule(attempt: u32, fence: u64, origin: u64, recover: bool) -> bool {
    !recover <==> attempt <= 1 && fence <= origin
}

pub open spec fn cold_home_release_guard_rule<'a, Source, Release>(
    source: Option<&'a Source>, release: Option<&'a Release>, required: bool,
    stage: ColdHomeReleaseStage, selected: Option<(&'a Source, &'a Release)>,
) -> bool {
    let eligible = match stage {
        ColdHomeReleaseStage::WarmAdoption { has_guarded_pool } => !has_guarded_pool,
        ColdHomeReleaseStage::ReservedHome { has_canary } => !has_canary,
    };
    match (source, release) {
        (Some(configured), Some(original)) =>
            if required && eligible { selected == Some((configured, original)) } else { selected is None },
        _ => selected is None,
    }
}

pub open spec fn cold_home_machine_lane_rule(machine: Option<&str>, image: &str, machine_lane: bool) -> bool {
    &&& (machine is None ==> !machine_lane)
    &&& (machine matches Some(released) ==> (machine_lane <==> released@ == image@))
}

pub open spec fn cold_home_guarded_pool_rule<Pool>(
    guarded: Option<Pool>, selected: ColdHomePoolSelection<Pool>,
) -> bool {
    &&& (selected is Matching <==> guarded is None)
    &&& (guarded matches Some(original) ==> selected == ColdHomePoolSelection::Guarded(original))
}

pub open spec fn cold_home_pool_recovery_rule<Detached, Pool>(
    observed: Option<ColdHomePoolReadback<Detached, Pool>>, route: ColdHomePoolRecovery<Detached, Pool>,
) -> bool {
    &&& (route == ColdHomePoolRecovery::Adopt(None) <==> observed is None)
    &&& (observed matches Some(ColdHomePoolReadback::Detached(detached)) ==> route == ColdHomePoolRecovery::Detached(detached))
    &&& (observed matches Some(ColdHomePoolReadback::Guarded(pool)) ==> route == ColdHomePoolRecovery::Adopt(Some(pool)))
}

pub open spec fn cold_home_scope_result_rule(
    observed: Option<bool>, result: Result<(), ColdHomeRuntimeRefusal>,
) -> bool {
    &&& (result == Ok(()) <==> observed == Some(true))
    &&& (result == Err(ColdHomeRuntimeRefusal::Fatal) <==> observed != Some(true))
}

pub open spec fn cold_home_pool_fallback_rule<E>(
    claim: Result<bool, E>, fallback: Result<(), ColdHomeWriteRefusal>,
) -> bool {
    &&& (fallback == Ok(()) <==> claim == Ok(false))
    &&& (fallback == Err(ColdHomeWriteRefusal::Retry) <==> claim != Ok(false))
}

pub open spec fn cold_home_runtime_evidence_rule<T>(
    evidence: Option<T>, selected: Result<T, ColdHomeRuntimeRefusal>,
) -> bool {
    &&& (selected == Err(ColdHomeRuntimeRefusal::Fatal) <==> evidence is None)
    &&& (evidence matches Some(original) ==> selected == Ok(original))
}

pub open spec fn cold_home_runtime_funding_rule(
    funding: Result<Option<u64>, bool>, selected: Result<Option<u64>, ColdHomeRuntimeRefusal>,
) -> bool {
    &&& (selected == Err(ColdHomeRuntimeRefusal::Retry) <==> funding == Err(true))
    &&& (selected == Err(ColdHomeRuntimeRefusal::Fatal) <==> funding == Err(false))
    &&& (funding matches Ok(original) ==> selected == Ok(original))
}

pub open spec fn cold_home_runtime_dispatch_rule(journaled: bool, route: ColdHomeRuntimeDispatch) -> bool {
    &&& (route is Journaled <==> journaled)
    &&& (route is Plain <==> !journaled)
}

pub open spec fn cold_home_next_rule<'a, Scope>(
    home: Option<ColdHomePreparation<'a, Scope>>, next: ColdHomeNext<'a, Scope>,
) -> bool {
    match home {
        Some(home) if !home.has_pool && !home.has_receipt && !home.released =>
            match home.scope {
                Some(original) => next == ColdHomeNext::PrepareOriginal(original),
                None => next is MissingScope,
            },
        _ => next is Advance,
    }
}

pub open spec fn cold_home_recheck_lease_rule<'a, 'home, Home, Lease>(
    has_runtime: bool, observed: &'home Home, expected: &'home Home, lease: Option<&'a Lease>,
    selected: Result<&'a Lease, ColdHomeWriteRefusal>,
) -> bool {
    if has_runtime || observed != expected {
        selected == Err(ColdHomeWriteRefusal::Retry)
    } else {
        match lease {
            Some(lease) => selected == Ok(lease),
            None => selected == Err(ColdHomeWriteRefusal::CustodyLost),
        }
    }
}

pub open spec fn cold_home_readback_rule<Parent, Error>(
    readback: Result<Option<Parent>, Error>, result: Result<Parent, ColdHomeWriteRefusal>,
) -> bool {
    &&& (result == Err(ColdHomeWriteRefusal::CustodyLost) <==> readback == Ok(None))
    &&& (result == Err(ColdHomeWriteRefusal::Retry) <==> readback is Err)
    &&& (readback matches Ok(Some(original)) ==> result == Ok(original))
}

pub open spec fn cold_home_needs_reservation_rule<Home>(existing: Option<&Home>, reserve: bool) -> bool {
    reserve <==> existing is None
}

pub open spec fn cold_home_reservation_rule<Reservation>(
    preview: Option<Reservation>, action: ColdHomeReservation<Reservation>,
) -> bool {
    &&& (action is Read <==> preview is None)
    &&& (preview matches Some(original) ==> action == ColdHomeReservation::Keep(original))
}

pub open spec fn cold_home_adoption_rule<Authority>(
    observed: Option<Authority>, action: ColdHomeAdoption<Authority>,
) -> bool {
    &&& (action is ReadClaim <==> observed is None)
    &&& (observed matches Some(original) ==> action == ColdHomeAdoption::Publish(original))
}

pub open spec fn cold_home_advance_rule<Home>(
    observed: Option<(Home, bool)>, action: ColdHomeAdvance<Home>,
) -> bool {
    &&& (action is Finished <==> observed is None)
    &&& (observed matches Some((home, false)) ==> action == ColdHomeAdvance::PublishPending(home))
    &&& (observed matches Some((home, true)) ==> action == ColdHomeAdvance::PublishBound(home))
}
}
