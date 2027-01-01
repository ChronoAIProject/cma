use cma_core_store::agent_commands::worker_writes::rules::{
    claims_observed_interrupt, inline_interrupt_rule, interrupt_batch, kept_back, lease_write,
    message_order_held, next_claimable, one_answer, parent_fence, selects_observed, BatchRefusal,
    ClaimChange, CommandPosition, LeaseWrite, ParentFence, QueuedRow,
};
use vstd::prelude::*;

verus! {
    fn equal(left: &u64, right: &u64) -> (same: bool)
        ensures same == (*left == *right),
    {
        *left == *right
    }

    pub fn a_held_message_keeps_back_every_later_message(held_before_restart: bool, control_ready: bool) {
        let held = QueuedRow { before_restart: held_before_restart, holds_messages: true, message: true, ready: false };
        let message = QueuedRow { before_restart: false, holds_messages: false, message: true, ready: true };
        let control = QueuedRow { before_restart: false, holds_messages: false, message: false, ready: control_ready };
        let rows = [held, message, control];
        let taken = next_claimable(&rows);
        proof {
            assert(rows@[0] == held && rows@[1] == message && rows@[2] == control);
            if !held_before_restart {
                assert(!rows@[0].before_restart && rows@[0].holds_messages);
                assert(message_order_held(rows@, 2) && kept_back(rows@, 1));
            } else {
                assert(!message_order_held(rows@, 2) && !kept_back(rows@, 1) && kept_back(rows@, 0));
            }
            assert(kept_back(rows@, 2) <==> !control_ready);
        }
        assert(taken == if held_before_restart { Some(1usize) } else if control_ready { Some(2usize) } else { None::<usize> }); // checks next_claimable_rule with worker_writes_client::a_held_message_keeps_back_every_later_message in worker_writes::a_held_message_keeps_back_every_later_message
    }

    pub fn only_the_observed_command_and_revision_are_taken(revision: u64) {
        let selected = CommandPosition { id: "first", revision: 4 };
        let unbound = selects_observed(None, selected);
        let other = selects_observed(Some(CommandPosition { id: "other", revision: 4 }), selected);
        let observed = selects_observed(Some(CommandPosition { id: "first", revision }), selected);
        proof { reveal_strlit("first"); reveal_strlit("other"); assert("first"@[0] != "other"@[0]); }
        assert(unbound && !other && (observed <==> revision == 4)); // checks observed_selection_rule with worker_writes_client::only_the_observed_command_and_revision_are_taken in worker_writes::only_the_observed_command_and_revision_are_taken
    }

    pub fn an_inline_claim_needs_the_unchanged_live_interrupt(current: u64, interrupt: bool, expired: bool) {
        let claimed = claims_observed_interrupt(&current, &7u64, equal, interrupt, expired);
        assert(claimed <==> (current == 7 && interrupt && !expired)); // checks inline_interrupt_rule with worker_writes_client::an_inline_claim_needs_the_unchanged_live_interrupt in worker_writes::an_inline_claim_needs_the_unchanged_live_interrupt
    }

    pub fn a_renewal_never_shortens_and_the_others_clear(expiry: u64) {
        let renewed = lease_write(ClaimChange::Renew { expires_at: 9u64, expiry: Some(expiry), retained: Some(5) });
        let unreadable = lease_write(ClaimChange::Renew { expires_at: 9u64, expiry: None, retained: Some(5) });
        let first = lease_write(ClaimChange::Renew { expires_at: 9u64, expiry: None, retained: None });
        let released = lease_write(ClaimChange::<u64>::Release);
        let rejected = lease_write(ClaimChange::<u64>::Reject);
        assert(renewed == (if expiry >= 5 { Some(LeaseWrite::Extend(9u64)) } else { None }) && unreadable.is_none() && first == Some(LeaseWrite::Extend(9u64)) && released == Some(LeaseWrite::<u64>::Clear) && rejected == Some(LeaseWrite::<u64>::Clear)); // checks lease_write_rule with worker_writes_client::a_renewal_never_shortens_and_the_others_clear in worker_writes::a_renewal_never_shortens_and_the_others_clear
    }

    pub fn only_a_present_parent_can_lose_its_fence(matched: u64) {
        let orphan = parent_fence(false, None, None);
        let first = parent_fence(true, None, None);
        let fenced = parent_fence(true, Some(1), None);
        let unmatched = parent_fence(true, Some(0), None);
        let gone = parent_fence(true, Some(0), Some(false));
        let observed = parent_fence(true, Some(matched), Some(true));
        assert(orphan == ParentFence::Held && first == ParentFence::Write && fenced == ParentFence::Held && unmatched == ParentFence::Find && gone == ParentFence::Held && observed == (if matched == 1 { ParentFence::Held } else { ParentFence::Lost })); // checks parent_fence_rule with worker_writes_client::only_a_present_parent_can_lose_its_fence in worker_writes::only_a_present_parent_can_lose_its_fence
    }

    pub fn a_batch_needs_both_rows_before_its_audit(command: u64, audited: bool) {
        let observed = interrupt_batch(Some(command), Some(1), audited);
        let lane = interrupt_batch(Some(1), Some(0), audited);
        let missing = interrupt_batch(None, Some(1), true);
        assert(lane == Err::<(), BatchRefusal>(BatchRefusal::Conflict) && missing == Err::<(), BatchRefusal>(BatchRefusal::Conflict) && (observed.is_ok() <==> command == 1 && audited) && (observed == Err::<(), BatchRefusal>(BatchRefusal::Corrupt) <==> command == 1 && !audited)); // checks interrupt_batch_rule with worker_writes_client::a_batch_needs_both_rows_before_its_audit in worker_writes::a_batch_needs_both_rows_before_its_audit
    }

    /// The same inputs have one answer.
    proof fn claims_observed_interrupt_has_one_answer<'a, Command, Same: Fn(&'a Command, &'a Command) -> bool>(
        current: &'a Command, observed: &'a Command, same: Same, interrupt: bool, expired: bool, one: bool, other: bool,
    )
        requires
            one_answer(same),
            inline_interrupt_rule(current, observed, same, interrupt, expired, one),
            inline_interrupt_rule(current, observed, same, interrupt, expired, other),
        ensures
            one == other,
    {
    }
}
