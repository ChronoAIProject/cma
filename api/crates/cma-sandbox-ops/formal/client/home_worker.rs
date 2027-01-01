use cma_sandbox_ops::worker::home::*;
use std::cmp::Ordering;

verus! {
pub fn check_cold_home_reservation_rule(preview: Option<(u64, bool)>) {
    let recorded = cold_home_reservation(Some((91u64, true)));
    let unread = cold_home_reservation(None::<(u64, bool)>);
    assert(recorded == ColdHomeReservation::Keep((91u64, true)) && unread is Read); // checks cold_home_reservation_rule with check_cold_home_reservation_rule in home_worker::cold_home_publication_uses_the_original_observation
    let selected = cold_home_reservation(preview);
    assert(preview matches Some(original) ==> selected == ColdHomeReservation::Keep(original));
}

pub fn check_cold_home_needs_reservation_rule(existing: Option<&u64>) {
    let absent = cold_home_needs_reservation(None::<&u64>);
    let present = cold_home_needs_reservation(Some(&77u64));
    assert(absent && !present); // checks cold_home_needs_reservation_rule with check_cold_home_needs_reservation_rule in home_worker::cold_home_publication_uses_the_original_observation
    let reserve = cold_home_needs_reservation(existing);
    assert(reserve <==> existing is None);
}

pub fn check_cold_home_adoption_rule(observed: Option<u64>) {
    let accepted = cold_home_adoption(Some(79u64));
    let absent = cold_home_adoption(None::<u64>);
    assert(accepted == ColdHomeAdoption::Publish(79u64) && absent is ReadClaim); // checks cold_home_adoption_rule with check_cold_home_adoption_rule in home_worker::cold_home_publication_uses_the_original_observation
    let selected = cold_home_adoption(observed);
    assert(observed matches Some(original) ==> selected == ColdHomeAdoption::Publish(original));
}

pub fn check_cold_home_advance_rule(observed: Option<(u64, bool)>) {
    let absent = cold_home_advance(None::<(u64, bool)>);
    let pending = cold_home_advance(Some((71u64, false)));
    let bound = cold_home_advance(Some((84u64, true)));
    assert(absent is Finished && pending == ColdHomeAdvance::PublishPending(71u64) && bound == ColdHomeAdvance::PublishBound(84u64)); // checks cold_home_advance_rule with check_cold_home_advance_rule in home_worker::cold_home_publication_uses_the_original_observation
    let selected = cold_home_advance(observed);
    assert(selected is Finished <==> observed is None);
    assert(observed matches Some((original, true)) ==> selected == ColdHomeAdvance::PublishBound(original));
}

pub fn check_cold_home_pool_recovery_rule(observed: Option<ColdHomePoolReadback<u64, u64>>) {
    let detached = cold_home_pool_recovery(Some(ColdHomePoolReadback::<u64, u64>::Detached(71)));
    let guarded = cold_home_pool_recovery(Some(ColdHomePoolReadback::<u64, u64>::Guarded(84)));
    let fresh = cold_home_pool_recovery(None::<ColdHomePoolReadback<u64, u64>>);
    assert(detached == ColdHomePoolRecovery::Detached(71) && guarded == ColdHomePoolRecovery::Adopt(Some(84)) && fresh == ColdHomePoolRecovery::Adopt(None)); // checks cold_home_pool_recovery_rule with check_cold_home_pool_recovery_rule in home_worker::cold_home_recovered_pool_and_scope_are_exact
    let ghost original = observed;
    let selected = cold_home_pool_recovery(observed);
    assert(original matches Some(ColdHomePoolReadback::Guarded(pool)) ==> selected == ColdHomePoolRecovery::Adopt(Some(pool)));
}

pub fn check_cold_home_scope_result_rule(observed: Option<bool>) {
    let accepted = cold_home_scope_result(Some(true));
    let foreign = cold_home_scope_result(Some(false));
    let missing = cold_home_scope_result(None);
    assert(accepted == Ok(()) && foreign == Err(ColdHomeRuntimeRefusal::Fatal) && missing == Err(ColdHomeRuntimeRefusal::Fatal)); // checks cold_home_scope_result_rule with check_cold_home_scope_result_rule in home_worker::cold_home_recovered_pool_and_scope_are_exact
    let selected = cold_home_scope_result(observed);
    assert(selected == Ok(()) <==> observed == Some(true));
}

pub fn check_cold_home_readback_rule(readback: Result<Option<u64>, u8>) {
    let observed = cold_home_readback(Ok::<_, u8>(Some(71u64)));
    let absent = cold_home_readback(Ok::<Option<u64>, u8>(None));
    let offline = cold_home_readback(Err::<Option<u64>, _>(7u8));
    assert(observed == Ok(71u64) && absent == Err(ColdHomeWriteRefusal::CustodyLost) && offline == Err(ColdHomeWriteRefusal::Retry)); // checks cold_home_readback_rule with check_cold_home_readback_rule in home_worker::cold_home_readback_keeps_original_disposition
    let selected = cold_home_readback(readback);
    assert(readback matches Ok(Some(original)) ==> selected == Ok(original));
    assert(selected == Err(ColdHomeWriteRefusal::CustodyLost) <==> readback == Ok(None));
}

pub fn check_cold_home_runtime_evidence_rule(evidence: Option<u64>) {
    let exact = cold_home_runtime_evidence(Some(71u64));
    let missing = cold_home_runtime_evidence(None::<u64>);
    assert(exact == Ok(71u64) && missing == Err(ColdHomeRuntimeRefusal::Fatal)); // checks cold_home_runtime_evidence_rule with check_cold_home_runtime_evidence_rule in home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
    let selected = cold_home_runtime_evidence(evidence);
    assert(selected is Ok <==> evidence is Some);
    assert(evidence matches Some(original) ==> selected == Ok(original));
}

pub fn check_cold_home_runtime_funding_rule(funding: Result<Option<u64>, bool>) {
    let cutoff = cold_home_runtime_funding(Ok(Some(71u64)));
    let unbilled = cold_home_runtime_funding(Ok(None));
    let retry = cold_home_runtime_funding(Err(true));
    let fatal = cold_home_runtime_funding(Err(false));
    assert(cutoff == Ok(Some(71u64)) && unbilled == Ok(None) && retry == Err(ColdHomeRuntimeRefusal::Retry) && fatal == Err(ColdHomeRuntimeRefusal::Fatal)); // checks cold_home_runtime_funding_rule with check_cold_home_runtime_funding_rule in home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
    let selected = cold_home_runtime_funding(funding);
    assert(funding matches Ok(original) ==> selected == Ok(original));
    assert(selected == Err(ColdHomeRuntimeRefusal::Retry) <==> funding == Err(true));
}

pub fn check_cold_home_runtime_dispatch_rule(journaled: bool) {
    let journal = cold_home_runtime_dispatch(true);
    let plain = cold_home_runtime_dispatch(false);
    assert(journal is Journaled && plain is Plain); // checks cold_home_runtime_dispatch_rule with check_cold_home_runtime_dispatch_rule in home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
    let selected = cold_home_runtime_dispatch(journaled);
    assert(selected is Journaled <==> journaled);
}

pub fn check_cold_home_guarded_pool_rule(guarded: Option<u64>) {
    let recovered = cold_home_guarded_pool(Some(49u64));
    let fresh = cold_home_guarded_pool(None::<u64>);
    assert(recovered == ColdHomePoolSelection::Guarded(49u64) && fresh is Matching); // checks cold_home_guarded_pool_rule with check_cold_home_guarded_pool_rule in home_worker::cold_home_pool_fallback_needs_no_guard_or_claim
    let selected = cold_home_guarded_pool(guarded);
    assert(selected is Matching <==> guarded is None);
    assert(guarded matches Some(original) ==> selected == ColdHomePoolSelection::Guarded(original));
}

pub fn check_cold_home_pool_fallback_rule(claim: Result<bool, u64>) {
    let unclaimed = cold_home_pool_fallback(Ok::<bool, u64>(false));
    let claimed = cold_home_pool_fallback(Ok::<bool, u64>(true));
    let unavailable = cold_home_pool_fallback(Err::<bool, u64>(7));
    assert(unclaimed == Ok(()) && claimed == Err(ColdHomeWriteRefusal::Retry) && unavailable == Err(ColdHomeWriteRefusal::Retry)); // checks cold_home_pool_fallback_rule with check_cold_home_pool_fallback_rule in home_worker::cold_home_pool_fallback_needs_no_guard_or_claim
    let selected = cold_home_pool_fallback(claim);
    assert(selected == Ok(()) <==> claim == Ok(false));
}

pub fn check_cold_home_machine_lane_rule(machine: Option<&str>, image: &str) {
    proof { reveal_strlit("machine"); reveal_strlit("machine-other"); }
    let matched = cold_home_machine_lane(Some("machine"), "machine");
    let foreign = cold_home_machine_lane(Some("machine"), "machine-other");
    let unconfigured = cold_home_machine_lane(None, "machine");
    assert(matched && !foreign && !unconfigured); // checks cold_home_machine_lane_rule with check_cold_home_machine_lane_rule in home_worker::cold_home_routes_exact_machine_image
    let selected = cold_home_machine_lane(machine, image);
    assert(selected <==> (machine matches Some(released) && released@ == image@));
}

pub fn check_cold_home_next_rule(
    home: Option<ColdHomePreparation<'_, u64>>,
) {
    let original = 73u64;
    let prepare = cold_home_next(Some(ColdHomePreparation {
        has_pool: false, has_receipt: false, released: false, scope: Some(&original),
    }));
    let missing = cold_home_next(Some(ColdHomePreparation {
        has_pool: false, has_receipt: false, released: false, scope: None::<&u64>,
    }));
    let released = cold_home_next(Some(ColdHomePreparation {
        has_pool: false, has_receipt: false, released: true, scope: Some(&original),
    }));
    assert(prepare == ColdHomeNext::PrepareOriginal(&original) && missing is MissingScope && released is Advance); // checks cold_home_next_rule with check_cold_home_next_rule in home_worker::cold_home_preparation_keeps_original_scope
    let ghost input = home;
    let selected = cold_home_next(home);
    assert(selected is Advance <==> input is None || (input matches Some(home)
        && (home.has_pool || home.has_receipt || home.released)));
    assert(selected matches ColdHomeNext::PrepareOriginal(scope)
        ==> (input matches Some(home) && home.scope == Some(scope)));
}

pub fn check_cold_home_recheck_lease_rule<'a, 'home, Lease, Home, Equal: FnOnce(&'home Home, &'home Home) -> bool>(
    has_runtime: bool, observed: &'home Home, expected: &'home Home, lease: Option<&'a Lease>, equal: Equal,
)
    requires !has_runtime ==> cold_home_equality_answers_once(equal, observed, expected),
{
    let selected = cold_home_recheck_lease(has_runtime, observed, expected, lease, equal);
    assert(selected is Ok <==> !has_runtime && observed == expected && lease.is_some()); // checks cold_home_recheck_lease_rule with check_cold_home_recheck_lease_rule in home_worker::cold_home_recheck_uses_exact_typed_preimage
    assert(selected == Err(ColdHomeWriteRefusal::Retry) <==> (has_runtime || observed != expected));
    assert(selected matches Ok(original) ==> lease == Some(original));
}

proof fn cold_home_recheck_lease_has_one_answer<'a, 'home, Home, Lease>(
    has_runtime: bool, observed: &'home Home, expected: &'home Home, lease: Option<&'a Lease>,
    one: Result<&'a Lease, ColdHomeWriteRefusal>, other: Result<&'a Lease, ColdHomeWriteRefusal>,
)
    requires
        cold_home_recheck_lease_rule(has_runtime, observed, expected, lease, one),
        cold_home_recheck_lease_rule(has_runtime, observed, expected, lease, other),
    ensures one == other,
{
}

pub fn check_cold_home_execution_rule(current: Option<&u64>, has_home: bool, configured: u64) {
    let keep = cold_home_execution(Some(&7u64), true, 91u64);
    let defer = cold_home_execution(None, false, 91u64);
    let persist = cold_home_execution(None, true, 91u64);
    assert(keep is Keep && defer == ColdHomeExecution::Defer(91u64) && persist == ColdHomeExecution::Persist(91u64)); // checks cold_home_execution_rule with check_cold_home_execution_rule in home_worker::cold_home_execution_keeps_pinned_policy
    let selected = cold_home_execution(current, has_home, configured);
    assert(selected is Keep <==> current is Some);
    assert(selected == ColdHomeExecution::Persist(configured) <==> current is None && has_home);
    assert(selected == ColdHomeExecution::Defer(configured) <==> current is None && !has_home);
}

pub fn check_cold_home_warm_pool_rule(configured: Option<&u64>, has_canary: bool) {
    let pool_id = 73u64;
    let original = cold_home_warm_pool(Some(&pool_id), false);
    let canary = cold_home_warm_pool(Some(&pool_id), true);
    let unavailable = cold_home_warm_pool(None::<&u64>, false);
    assert(original == Some(&pool_id) && canary is None && unavailable is None); // checks cold_home_warm_pool_rule with check_cold_home_warm_pool_rule in home_worker::cold_home_pool_recovery_keeps_original_fence
    let selected = cold_home_warm_pool(configured, has_canary);
    assert(has_canary ==> selected is None);
    assert(!has_canary ==> selected == configured);
}

pub fn check_cold_home_recover_pool_rule(attempt: u32, fence: u64, origin: u64) {
    let first = cold_home_recover_pool(1, 8, 8);
    let retry = cold_home_recover_pool(2, 8, 8);
    let takeover = cold_home_recover_pool(1, 9, 8);
    let past_origin = cold_home_recover_pool(1, 7, 8);
    assert(!first && retry && takeover && !past_origin); // checks cold_home_recover_pool_rule with check_cold_home_recover_pool_rule in home_worker::cold_home_pool_recovery_keeps_original_fence
    let recover = cold_home_recover_pool(attempt, fence, origin);
    assert(recover <==> attempt >= 2 || fence > origin);
}

pub fn check_cold_home_release_guard_rule(
    source: Option<&u64>, release: Option<&u64>, required: bool, guarded: bool, canary: bool,
) {
    let primary = 71u64;
    let original = 73u64;
    let fresh = cold_home_release_guard(Some(&primary), Some(&original), true, ColdHomeReleaseStage::WarmAdoption { has_guarded_pool: false });
    let resumed = cold_home_release_guard(Some(&primary), Some(&original), true, ColdHomeReleaseStage::WarmAdoption { has_guarded_pool: true });
    let reserved = cold_home_release_guard(Some(&primary), Some(&original), true, ColdHomeReleaseStage::ReservedHome { has_canary: false });
    let canary_reserve = cold_home_release_guard(Some(&primary), Some(&original), true, ColdHomeReleaseStage::ReservedHome { has_canary: true });
    assert(fresh == Some((&primary, &original)) && resumed is None && reserved == Some((&primary, &original)) && canary_reserve is None); // checks cold_home_release_guard_rule with check_cold_home_release_guard_rule in home_worker::cold_home_release_keeps_the_original_source_and_value
    let warm = cold_home_release_guard(source, release, required, ColdHomeReleaseStage::WarmAdoption { has_guarded_pool: guarded });
    let plain = cold_home_release_guard(source, release, required, ColdHomeReleaseStage::ReservedHome { has_canary: canary });
    assert(warm is Some <==> source is Some && release is Some && required && !guarded);
    assert(plain is Some <==> source is Some && release is Some && required && !canary);
    assert(warm matches Some((check, selected)) ==> source == Some(check) && release == Some(selected));
    assert(plain matches Some((check, selected)) ==> source == Some(check) && release == Some(selected));
}

pub fn check_cold_home_receipt_action_rule(raw: ColdHomeStoreDispatch<u64>) {
    let first = cold_home_receipt_action(ColdHomeStoreDispatch::<u64>::First);
    let replayed = cold_home_receipt_action(ColdHomeStoreDispatch::<u64>::Observe);
    let accepted = cold_home_receipt_action(ColdHomeStoreDispatch::Accepted(91u64));
    assert(first is FinishOriginal && replayed is ReadObserved && accepted == ColdHomeReceiptAction::KeepAccepted(91u64)); // checks cold_home_receipt_action_rule with check_cold_home_receipt_action_rule in home_worker::cold_home_dispatch_keeps_original_receipt_and_effect
    let ghost original = raw;
    let selected = cold_home_receipt_action(raw);
    assert(original matches ColdHomeStoreDispatch::Accepted(ack) ==> selected == ColdHomeReceiptAction::KeepAccepted(ack));
}

pub fn check_accepted_home_needs_provider_check_rule<'a, T, Equal: FnOnce(&'a T, &'a T) -> bool>(
    observed: Option<&'a T>, accepted: &'a T, equal: Equal,
)
    requires observed matches Some(receipt) ==> cold_home_equality_answers_once(equal, receipt, accepted),
{
    let verify = accepted_home_needs_provider_check(observed, accepted, equal);
    let ghost compatible = match observed {
        Some(receipt) => verify == (receipt != accepted),
        None => verify,
    };
    assert(compatible); // checks accepted_home_needs_provider_check_rule with check_accepted_home_needs_provider_check_rule in home_worker::cold_home_dispatch_keeps_original_receipt_and_effect
}

proof fn accepted_home_needs_provider_check_has_one_answer<Receipt>(
    observed: Option<&Receipt>, accepted: &Receipt, one: bool, other: bool,
)
    requires
        accepted_home_needs_provider_check_rule(observed, accepted, one),
        accepted_home_needs_provider_check_rule(observed, accepted, other),
    ensures one == other,
{
}

pub fn check_cold_home_progress_timestamp_rule(observed: Ordering) {
    let earlier = cold_home_progress_timestamp(Ordering::Less);
    let same = cold_home_progress_timestamp(Ordering::Equal);
    let later = cold_home_progress_timestamp(Ordering::Greater);
    assert(earlier && same && !later); // checks cold_home_progress_timestamp_rule with check_cold_home_progress_timestamp_rule in home_worker::cold_home_revision_keeps_the_later_timestamp
    let use_sample = cold_home_progress_timestamp(observed);
    assert(use_sample <==> (observed is Less || observed is Equal));
}

pub fn check_cold_home_entry_rule(runtime: Option<&u64>) {
    let absent = cold_home_entry(None::<&u64>);
    let bound = cold_home_entry(Some(&71u64));
    assert(absent && !bound); // checks cold_home_entry_rule with check_cold_home_entry_rule in home_worker::cold_home_entry_requires_no_runtime
    let enter = cold_home_entry(runtime);
    assert(enter <==> runtime is None);
}

pub fn check_cold_home_progress_release_rule(release: Option<&u64>) {
    let ordinary = cold_home_progress_release(None::<&u64>);
    let release_id = 81u64;
    let bound = cold_home_progress_release(Some(&release_id));
    assert(ordinary is None && bound == Some(&release_id)); // checks cold_home_progress_release_rule with check_cold_home_progress_release_rule in home_worker::cold_home_progress_uses_only_the_supplied_release
    let chosen = cold_home_progress_release(release);
    assert(chosen == release);
}

pub fn check_cold_home_recheck_budget_rule(lease: i64, deadline: i64, now: i64) {
    let lease_bound = cold_home_recheck_budget(7, 9, 5);
    let hard_bound = cold_home_recheck_budget(9, 6, 5);
    let at_deadline = cold_home_recheck_budget(9, 5, 5);
    let expired = cold_home_recheck_budget(9, 4, 5);
    let saturated = cold_home_recheck_budget(i64::MAX, i64::MAX, i64::MIN);
    assert(lease_bound == Some(2u64) && hard_bound == Some(1u64) && at_deadline == Some(0u64) && expired is None && saturated == Some(i64::MAX as u64)); // checks cold_home_recheck_budget_rule with check_cold_home_recheck_budget_rule in home_worker::cold_home_recheck_uses_the_first_deadline
    let budget = cold_home_recheck_budget(lease, deadline, now);
    assert(budget is None <==> now > lease || now > deadline);
    assert(budget == Some(0u64) <==> now <= lease && now <= deadline && (now == lease || now == deadline));
}

pub fn check_cold_home_begin_result_rule(observed: Option<ColdHomeWrite>) {
    let skipped = cold_home_begin_result(None);
    let applied = cold_home_begin_result(Some(ColdHomeWrite::Applied));
    let stale = cold_home_begin_result(Some(ColdHomeWrite::StaleFence));
    let superseded = cold_home_begin_result(Some(ColdHomeWrite::Superseded));
    let offline = cold_home_begin_result(Some(ColdHomeWrite::StoreError));
    assert(skipped == Ok(false) && applied == Ok(true) && stale == Ok(false) && superseded == Ok(false) && offline == Err(ColdHomeWriteRefusal::Retry)); // checks cold_home_begin_result_rule with check_cold_home_begin_result_rule in home_worker::cold_home_confirm_observes_only_the_selected_writes
    let route = cold_home_begin_result(observed);
    assert(route == Ok(true) <==> observed == Some(ColdHomeWrite::Applied));
    assert(route is Err <==> observed == Some(ColdHomeWrite::StoreError));
}

pub fn check_cold_home_publish_result_rule(observed: ColdHomeWrite) {
    let applied = cold_home_publish_result(ColdHomeWrite::Applied);
    let stale = cold_home_publish_result(ColdHomeWrite::StaleFence);
    let superseded = cold_home_publish_result(ColdHomeWrite::Superseded);
    let offline = cold_home_publish_result(ColdHomeWrite::StoreError);
    assert(applied == Ok(()) && stale == Err(ColdHomeWriteRefusal::CustodyLost) && superseded == Err(ColdHomeWriteRefusal::Retry) && offline == Err(ColdHomeWriteRefusal::Retry)); // checks cold_home_publish_result_rule with check_cold_home_publish_result_rule in home_worker::cold_home_confirm_observes_only_the_selected_writes
    let result = cold_home_publish_result(observed);
    assert(result is Ok <==> observed is Applied);
    assert(result == Err(ColdHomeWriteRefusal::CustodyLost) <==> observed is StaleFence);
}

pub fn check_cold_home_journal_rule(has_journal: bool, has_home: bool) {
    let retained = cold_home_journal(true, true);
    let plain = cold_home_journal(false, true);
    let unassigned = cold_home_journal(false, false);
    let route = cold_home_journal(has_journal, has_home);
    assert(retained is Journaled && plain is Plain && unassigned is ObserveCapability); // checks cold_home_journal_rule with check_cold_home_journal_rule in home_worker::cold_home_journal_previews_only_unassigned_homes
    assert(route is Journaled <==> has_journal);
    assert(route is Plain <==> !has_journal && has_home);
    assert(route is ObserveCapability <==> !has_journal && !has_home);
}

pub fn check_home_observation_rule(
    observed: u64, current: u64, earlier: &[u8], later: &[u8],
) {
    let record = 73u64;
    let foreign = 79u64;
    proof {
        use cma_types::content_digest::order::{first_difference, lex_less, symbol};
        if lex_less(earlier@, earlier@) {
            let i = choose |i: int| first_difference(earlier@, earlier@, i);
            assert(symbol(earlier@, i) == symbol(earlier@, i));
            assert(false);
        }
    }
    let accepted = home_observation_matches(7, 9, earlier, earlier, &record, &record,
        |left: &u64, right: &u64| -> (same: bool) ensures same == (left == right) { *left == *right });
    let refused = home_observation_matches(7, 9, earlier, earlier, &record, &foreign,
        |left: &u64, right: &u64| -> (same: bool) ensures same == (left == right) { *left == *right });
    assert(accepted && !refused); // checks home_observation_rule with check_home_observation_rule in home_worker::home_observation_rule
    let selected = home_observation_matches(observed, current, earlier, later, &record, &record,
        |left: &u64, right: &u64| -> (same: bool) ensures same == (left == right) { *left == *right });
    assert(selected ==> current >= observed);
}

proof fn home_observation_matches_has_one_answer<Parent>(
    observed: u64, current: u64, earlier: &[u8], later: &[u8],
    normalized: &Parent, readback: &Parent, one: bool, other: bool,
)
    requires
        home_observation_rule(observed, current, earlier, later, normalized, readback, one),
        home_observation_rule(observed, current, earlier, later, normalized, readback, other),
    ensures one == other,
{
}
}
