use cma_conversation_service::execution_policy::*;

verus! {

pub fn credit_reader_error_never_uses_ordinary_authority<A, E>(authority: A, error: E) {
    let rejected = credit_authority_route::<&A, &E>(Err(&error));
    assert(match rejected { CreditAuthority::Refuse(reason) => reason == &error, _ => false }); // checks credit_authority_route_rule with credit_reader_error_never_uses_ordinary_authority in credit_route_preserves_reader_result
    let issued = credit_authority_route::<&A, &E>(Ok(Some(&authority)));
    assert(match issued { CreditAuthority::Execute(proof) => proof == &authority, _ => false });
    let absent = credit_authority_route::<&A, &E>(Ok(None));
    assert(absent is Ordinary);
}

pub fn short_lease_requires_durable_readback(current: bool, target: bool, window: Option<QueueLeaseWindow>) {
    let selected = command_readback_route(current, target, window);
    let exact = QueueLeaseWindow { expiry: "deadline", deadline: "deadline", expiry_second: None, deadline_second: None };
    let short = QueueLeaseWindow { expiry: "x", deadline: "deadline", expiry_second: Some(10), deadline_second: Some(11) };
    let same_text = command_readback_route(true, true, Some(exact));
    let too_short = command_readback_route(true, true, Some(short));
    let stale = command_readback_route(false, true, Some(exact));
    proof { reveal_strlit("x"); reveal_strlit("deadline"); }
    assert((selected is ReuseInterruptClaim ==> current && target) && same_text is ReuseInterruptClaim && too_short is ReadDurableClaim && stale is Reauthorize); // checks command_readback_route_rule with short_lease_requires_durable_readback in command_fast_paths_keep_exact_authority_and_queue_window
}

pub fn wait_and_startup_do_not_use_cached_lineage() {
    let ready = cached_lineage_route(CachedLineage::Eligible, false, true, false, true, true);
    let startup = cached_lineage_route(CachedLineage::Eligible, false, true, true, true, true);
    let wait = cached_lineage_route(CachedLineage::WaitingForTurn, true, true, false, true, true);
    assert(ready is UseCachedLineage && startup is InspectCurrentLineage && wait is WaitForTurn); // checks cached_lineage_route_rule with wait_and_startup_do_not_use_cached_lineage in command_fast_paths_keep_exact_authority_and_queue_window
}

pub fn interrupts_expire_at_the_exact_deadline(deadline: Option<u64>, observed: Option<u64>) {
    let expired = interrupt_queue_expired(true, deadline, observed);
    let before = interrupt_queue_expired(true, Some(11), Some(10));
    let at = interrupt_queue_expired(true, Some(11), Some(11));
    let ordinary = interrupt_queue_expired(false, Some(11), Some(12));
    assert((expired ==> deadline is Some && observed is Some && observed->Some_0 >= deadline->Some_0) && !before && at && !ordinary); // checks interrupt_expiry_rule with interrupts_expire_at_the_exact_deadline in command_fast_paths_keep_exact_authority_and_queue_window
}

pub fn executable_continuation_must_have_guard(revival: bool, continuation: bool, guard: bool) {
    let selected = authorized_command_route(revival, continuation, guard);
    let absent = authorized_command_route(false, true, false);
    let attach = authorized_command_route(false, true, true);
    let retained = authorized_command_route(true, true, false);
    assert((selected is AttachSourceGuard ==> !revival && continuation && guard) && absent is RefuseMissingGuard && attach is AttachSourceGuard && retained is ReturnRevival); // checks authorized_command_route_rule with executable_continuation_must_have_guard in command_fast_paths_keep_exact_authority_and_queue_window
}

} // verus!
