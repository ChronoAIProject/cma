use cma_core_store::lifecycle_transaction::commit::rules::{
    active_turn_changes, change_is_written_here, checkpoint_fence_follows_scope, lifecycle_guard, next_attempt,
    source_ended, AttemptCause, AttemptNext, Attempts, LifecycleEvent, LifecycleGuard,
};
use vstd::prelude::*;

verus! {
    pub fn contention_and_new_owners_are_counted_apart() {
        let fresh = Attempts { contended: 0, refreshed: 0 };
        let first = next_attempt(fresh, 5, AttemptCause::Contention);
        let second = next_attempt(Attempts { contended: 1, refreshed: 2 }, 5, AttemptCause::Contention);
        let third = next_attempt(Attempts { contended: 2, refreshed: 0 }, 5, AttemptCause::Contention);
        let last = next_attempt(Attempts { contended: 3, refreshed: 0 }, 5, AttemptCause::Contention);
        let spent = next_attempt(Attempts { contended: 4, refreshed: 0 }, 5, AttemptCause::Contention);
        let owners = next_attempt(Attempts { contended: 3, refreshed: 4 }, 5, AttemptCause::Members);
        let endless = next_attempt(Attempts { contended: 0, refreshed: 5 }, 5, AttemptCause::Members);
        let ghost waits = first == (AttemptNext::Run { spent: Attempts { contended: 1, refreshed: 0 }, delay_ms: Some(10) })
            && second == (AttemptNext::Run { spent: Attempts { contended: 2, refreshed: 2 }, delay_ms: Some(20) })
            && third == (AttemptNext::Run { spent: Attempts { contended: 3, refreshed: 0 }, delay_ms: Some(40) })
            && last == (AttemptNext::Run { spent: Attempts { contended: 4, refreshed: 0 }, delay_ms: Some(80) });
        let ghost exact = waits && spent is Stop && endless is Stop
            && owners == (AttemptNext::Run { spent: Attempts { contended: 3, refreshed: 5 }, delay_ms: None });
        assert(exact); // checks next_attempt_rule with lifecycle_commit_client::contention_and_new_owners_are_counted_apart in lifecycle_commit::contention_and_new_owners_are_counted_apart
    }

    pub fn a_segmented_log_fences_its_checkpoint_first<R>(row: R) {
        let segmented = checkpoint_fence_follows_scope(Some(row));
        let whole = checkpoint_fence_follows_scope(None::<R>);
        assert(!segmented && whole); // checks checkpoint_fence_order_rule with lifecycle_commit_client::a_segmented_log_fences_its_checkpoint_first in lifecycle_commit::a_segmented_log_fences_its_checkpoint_first
    }

    pub fn a_published_agent_is_not_written_again<R>(published: R) {
        let segmented = change_is_written_here(Some(published));
        let whole = change_is_written_here(None::<R>);
        assert(!segmented && whole); // checks unsegmented_change_rule with lifecycle_commit_client::a_published_agent_is_not_written_again in lifecycle_commit::a_published_agent_is_not_written_again
    }

    pub fn a_text_ends_with_its_turn() {
        let idle = active_turn_changes(None, None);
        let same = active_turn_changes(Some(3), Some(3));
        let next = active_turn_changes(Some(3), Some(4));
        let ended = active_turn_changes(Some(3), None);
        let started = active_turn_changes(None, Some(3));
        assert(!idle && !same && next && ended && started); // checks active_turn_change_rule with lifecycle_commit_client::a_text_ends_with_its_turn in lifecycle_commit::a_text_ends_with_its_turn
    }

    pub fn the_ending_event_counts_wherever_it_stands(none: &[u64], other: &[u64], first: &[u64], last: &[u64])
        requires none@.len() == 0, other@ == seq![1u64], first@ == seq![7u64, 1u64], last@ == seq![1u64, 7u64],
    {
        let named = |event: &u64| -> (name: LifecycleEvent) ensures name == (if *event == 7 { LifecycleEvent::RecoveryQuiesced } else { LifecycleEvent::Other }), { if *event == 7 { LifecycleEvent::RecoveryQuiesced } else { LifecycleEvent::Other } };
        let empty = source_ended(none, named);
        let unrelated = source_ended(other, named);
        let begins = source_ended(first, named);
        let ends = source_ended(last, named);
            proof { assert(first@[0] == 7u64 && last@[1] == 7u64 && other@[0] == 1u64); }
        assert(!empty && !unrelated && begins && ends); // checks source_ended_rule with lifecycle_commit_client::the_ending_event_counts_wherever_it_stands in lifecycle_commit::the_ending_event_counts_wherever_it_stands
    }

    pub fn a_source_ends_only_with_its_event(other: &[u64], ending: &[u64], transition: bool)
        requires other@ == seq![1u64], ending@ == seq![7u64, 1u64],
    {
        let named = |event: &u64| -> (name: LifecycleEvent) ensures name == (if *event == 7 { LifecycleEvent::RecoveryQuiesced } else { LifecycleEvent::Other }), { if *event == 7 { LifecycleEvent::RecoveryQuiesced } else { LifecycleEvent::Other } };
        let recovery = lifecycle_guard(ending, named, true, transition);
        let unnamed = lifecycle_guard(ending, named, false, transition);
        let silent = lifecycle_guard(other, named, true, transition);
        let ordinary = lifecycle_guard(other, named, false, transition);
            proof { assert(ending@[0] == 7u64 && other@[0] == 1u64); }
        let ghost exact = recovery is Recovery && unnamed is Refuse && silent is Refuse
            && ordinary == (if transition { LifecycleGuard::Claim } else { LifecycleGuard::Revision });
        assert(exact); // checks lifecycle_guard_rule with lifecycle_commit_client::a_source_ends_only_with_its_event in lifecycle_commit::a_source_ends_only_with_its_event
    }

    #[allow(unused_imports)]
    use cma_core_store::lifecycle_transaction::commit::rules::*;

    /// The same inputs have one answer.
    proof fn source_ended_has_one_answer<E, Call1: Fn(&E) -> LifecycleEvent>(
        events: &[E], named: Call1, one: bool, other: bool,
    )
        requires
            forall|i: int| 0 <= i < events@.len() ==> named.requires((&#[trigger] events@[i],)),
            one_name(events, named),
            source_ended_rule(events, named, one),
            source_ended_rule(events, named, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn lifecycle_guard_has_one_answer<E, Call1: Fn(&E) -> LifecycleEvent>(
        events: &[E], named: Call1, operation: bool, transition: bool, one: LifecycleGuard, other: LifecycleGuard,
    )
        requires
            forall|i: int| 0 <= i < events@.len() ==> named.requires((&#[trigger] events@[i],)),
            one_name(events, named),
            lifecycle_guard_rule(events, named, operation, transition, one),
            lifecycle_guard_rule(events, named, operation, transition, other),
        ensures
            one == other,
    {
    }
}
