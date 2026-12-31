use cma_operation_runner::ownership::{LifecycleResource, OwnerIdentity as BatchOwner};
use cma_sandbox_domain::ownership::OwnershipError as RenewalRefusal;
use cma_operation_runner::agent_ownership::{
    acquisition_rules::AttemptEnd,
    store_renewal_rules::{
        admitted_renewal, batch_is_complete, command_fits, lease_end_ms, lifecycle_answer,
        next_retry_delay_ms, readback_confirms_batch,
        readback_is_ordered, renewal_failure, terminal_statuses, RenewalEnd,
        readback_proves_nothing, renewal_window, token_joins_batch, CommitProof, LifecycleAnswer,
    },
};

verus! {

pub fn check_renewal_batch() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let peer = token_joins_batch("a", "a", false);
    let twice = token_joins_batch("a", "a", true);
    let foreign = token_joins_batch("a", "b", false);
    assert(peer && !twice && !foreign); // checks batch_member_result with check_renewal_batch in store_renewal_rules::a_batch_names_one_member_and_each_agent_once
    let named: [BatchOwner; 1] = [BatchOwner { agent_id: "a", instance_id: "a", epoch: 7, protocol: 2 }];
    let newer: [Option<BatchOwner>; 1] = [Some(BatchOwner { agent_id: "a", instance_id: "a", epoch: 8, protocol: 2 })];
    let exact: [Option<BatchOwner>; 1] = [Some(named[0])];
    let absent: [Option<BatchOwner>; 1] = [None];
    assert(named@[0].epoch == 7 && newer@[0]->Some_0.epoch == 8 && exact@[0] == Some(named@[0]) && absent@[0] is None);
    let whole = batch_is_complete(1, &exact, &named);
    let missing = batch_is_complete(1, &absent, &named);
    let changed = batch_is_complete(1, &newer, &named);
    let extra = batch_is_complete(2, &exact, &named);
    assert(whole && !missing && !changed && !extra); // checks complete_batch_result with check_renewal_batch in store_renewal_rules::a_batch_needs_every_owner_unchanged
    let proposed: [(BatchOwner, i64); 1] = [(named[0], 9)];
    let returned: [Option<(BatchOwner, i64)>; 1] = [Some((named[0], 9))];
    let shorter: [Option<(BatchOwner, i64)>; 1] = [Some((named[0], 8))];
    assert(proposed@[0].1 == 9 && returned@[0] == Some(proposed@[0]) && shorter@[0]->Some_0.1 == 8);
    let confirmed = readback_confirms_batch(1, &returned, &proposed);
    let other_end = readback_confirms_batch(1, &shorter, &proposed);
    assert(confirmed && !other_end); // checks confirmed_batch_result with check_renewal_batch in store_renewal_rules::a_readback_needs_the_exact_owner_and_expiry
    let refused = admitted_renewal(Err::<Option<u8>, RenewalRefusal>(RenewalRefusal::Stale), String::new());
    let unadmitted = admitted_renewal(Ok::<Option<u8>, RenewalRefusal>(None), String::new());
    let leased = admitted_renewal(Ok::<Option<u8>, RenewalRefusal>(Some(7)), String::new());
    assert(refused == Err::<u8, RenewalRefusal>(RenewalRefusal::Stale) && unadmitted is Err && unadmitted->Err_0 is Unavailable && leased == Ok::<u8, RenewalRefusal>(7)); // checks admitted_renewal_result with check_renewal_batch in store_renewal_rules::a_renewal_without_a_permit_is_unavailable
}

pub fn check_renewal_record() {
    let leased = renewal_failure(RenewalEnd::Leased);
    let stale = renewal_failure(RenewalEnd::Stale);
    let queued = renewal_failure(RenewalEnd::Unadmitted);
    let elapsed = renewal_failure(RenewalEnd::Elapsed);
    assert(leased is None && stale->Some_0@ == "stale"@ && queued->Some_0@ == "store_unavailable"@ && elapsed->Some_0@ == "transaction_deadline"@); // checks renewal_failure_result with check_renewal_record in store_renewal_rules::a_failed_renewal_is_recorded_under_its_cause
    let outbox = terminal_statuses(LifecycleResource::Outbox);
    let agent = terminal_statuses(LifecycleResource::Agent);
    assert(outbox is Delivery && agent is Workload); // checks terminal_statuses_result with check_renewal_record in store_renewal_rules::only_an_outbox_entry_ends_by_delivery
    let ordered = readback_is_ordered(1, Some(7));
    let missing = readback_is_ordered(0, Some(7));
    let untimed = readback_is_ordered(1, None);
    assert(ordered && !missing && !untimed); // checks ordered_readback_result with check_renewal_record in store_renewal_rules::an_unknown_commit_is_read_back_behind_the_member_row
    let whole = command_fits(12, 12);
    let long = command_fits(13, 12);
    assert(whole && !long); // checks command_size_result with check_renewal_record in store_renewal_rules::a_command_stays_within_its_limit
}

pub fn check_renewal_time() {
    let own = renewal_window(None);
    let short = renewal_window(Some(1_000));
    let long = renewal_window(Some(9_000_000_000));
    assert(own.total_ns == own.admission_ns && short.total_ns == 1_000 && short.admission_ns == 750 && long.total_ns == own.total_ns && long.admission_ns < own.admission_ns); // checks store_renewal_window_result with check_renewal_time in store_renewal_rules::a_callers_cutoff_keeps_a_quarter_free_of_queueing
    let doubled = next_retry_delay_ms(5, 50);
    let longest = next_retry_delay_ms(40, 50);
    assert(doubled == 10 && longest == 50); // checks retry_delay_result with check_renewal_time in store_renewal_rules::a_retry_delay_doubles_up_to_its_limit
    let end = lease_end_ms(10, 15_000);
    let overflow = lease_end_ms(i64::MAX, 1);
    assert(end == Some(15_010i64) && overflow is None); // checks lease_end_result with check_renewal_time in store_renewal_rules::a_lease_end_that_cannot_be_stored_is_refused
}

pub fn check_lifecycle_renewal() {
    let all = lifecycle_answer(AttemptEnd::<u8>::Committed, 2, 2, 2);
    let late = lifecycle_answer(AttemptEnd::<u8>::Committed, 2, 1, 2);
    let unknown = lifecycle_answer(AttemptEnd::Unknown(1u8), 2, 2, 2);
    let aborted = lifecycle_answer(AttemptEnd::KnownAbort(2u8), 0, 0, 2);
    let failed = lifecycle_answer(AttemptEnd::Failed(3u8), 0, 0, 2);
    assert(all is AllRenewed && late == LifecycleAnswer::<u8>::ReadBack(CommitProof::Confirmed) && unknown == LifecycleAnswer::<u8>::ReadBack(CommitProof::Unknown) && aborted == LifecycleAnswer::Repeat(2u8) && failed == LifecycleAnswer::Unavailable(3u8)); // checks lifecycle_answer_result with check_lifecycle_renewal in store_renewal_rules::only_a_known_abort_repeats_a_lifecycle_renewal
    let nothing = readback_proves_nothing(CommitProof::Unknown, 0);
    let some = readback_proves_nothing(CommitProof::Unknown, 1);
    let settled = readback_proves_nothing(CommitProof::Confirmed, 0);
    assert(nothing && !some && !settled); // checks lifecycle_readback_result with check_lifecycle_renewal in store_renewal_rules::an_empty_readback_after_an_unknown_commit_proves_nothing
}

}
