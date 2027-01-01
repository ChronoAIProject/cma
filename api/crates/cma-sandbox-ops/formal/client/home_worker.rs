use cma_sandbox_ops::worker::home::*;
use std::cmp::Ordering;

verus! {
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
    requires observed matches Some(receipt) ==> equal.requires((receipt, accepted)),
{
    let verify = accepted_home_needs_provider_check(observed, accepted, equal);
    let ghost compatible = match observed {
        Some(receipt) => equal.ensures((receipt, accepted), !verify),
        None => verify,
    };
    assert(compatible); // checks accepted_home_needs_provider_check_rule with check_accepted_home_needs_provider_check_rule in home_worker::cold_home_dispatch_keeps_original_receipt_and_effect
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

pub fn check_cold_home_begin_result_rule(observed: ColdHomeWrite) {
    let applied = cold_home_begin_result(ColdHomeWrite::Applied);
    let stale = cold_home_begin_result(ColdHomeWrite::StaleFence);
    let superseded = cold_home_begin_result(ColdHomeWrite::Superseded);
    let offline = cold_home_begin_result(ColdHomeWrite::StoreError);
    assert(applied == Ok(true) && stale == Ok(false) && superseded == Ok(false) && offline == Err(ColdHomeWriteRefusal::Retry)); // checks cold_home_begin_result_rule with check_cold_home_begin_result_rule in home_worker::cold_home_confirm_observes_only_the_selected_writes
    let route = cold_home_begin_result(observed);
    assert(route == Ok(true) <==> observed is Applied);
    assert(route is Err <==> observed is StoreError);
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

pub fn check_home_observation_rule(observed: u64, current: u64, activity_current: bool, exact_preimage: bool) {
    let result = home_observation_matches(observed, current, activity_current, exact_preimage);
    assert(result ==> current >= observed && activity_current && exact_preimage);
    let accepted = home_observation_matches(7, 9, true, true);
    assert(accepted);
    let refused = home_observation_matches(7, 9, true, false);
    assert(!refused); // checks home_observation_rule with check_home_observation_rule in home_worker::home_observation_rule
}
}
