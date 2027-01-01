use cma_core_store::agent_commands::{
    legacy_evidence::rules::{Delivery, DeliveryState},
    turn_cancel_publication::rules::{
        entry_ends_turn, missed_stop_step, observes_interrupt, open_stop_holds, publication_closes_stop, stop_end, stop_is_eligible,
        stop_is_final, stopped_message_holds, LoggedDelivery, MissedStop, OpenStop, PublishedEnd, SentCommand, StopEnd,
    },
};
use vstd::prelude::*;

verus! {
    pub fn a_publication_closes_the_turn_of_its_stop(ready: bool, in_turn: bool, interrupt: bool, turn: u64, generation: u64) {
        let own = publication_closes_stop(PublishedEnd { ready, in_turn, turn_before: Some(turn), generation_before: Some(generation), interrupt, turn: 7, generation: 3 });
        let idle = publication_closes_stop(PublishedEnd { ready: true, in_turn: false, turn_before: None, generation_before: Some(3), interrupt: true, turn: 7, generation: 3 });
        let stopped = publication_closes_stop(PublishedEnd { ready: true, in_turn: false, turn_before: Some(7), generation_before: None, interrupt: true, turn: 7, generation: 3 });
        assert(own == (ready && !in_turn && interrupt && turn == 7 && generation == 3) && !idle && !stopped); // checks published_end_rule with turn_cancel_publication_client::a_publication_closes_the_turn_of_its_stop in turn_cancel_publication::a_publication_closes_the_turn_of_its_stop
    }

    pub fn only_the_end_of_this_turn_is_its_cutoff(ended: u64) {
        let end = entry_ends_turn(Some(ended), 7);
        let other = entry_ends_turn(None, 7);
        assert(end == (ended == 7) && !other); // checks turn_end_rule with turn_cancel_publication_client::only_the_end_of_this_turn_is_its_cutoff in turn_cancel_publication::only_the_end_of_this_turn_is_its_cutoff
    }

    pub fn a_pending_write_keeps_the_stop_open(written: bool, sequence: u64, operation: u64, turn: u64) {
        proof { reveal_strlit("interrupt"); reveal_strlit("steer"); assert("interrupt"@.len() != "steer"@.len()); }
        let observed = Delivery { operation, kind: "interrupt", state: DeliveryState::ExecutionObserved };
        let own: &[LoggedDelivery<'_>] = &[LoggedDelivery { sequence: 1, delivery: None }, LoggedDelivery { sequence, delivery: Some(observed) }];
        let fenced: &[LoggedDelivery<'_>] = &[LoggedDelivery { sequence: 8, delivery: Some(Delivery { operation: 7, kind: "interrupt", state: DeliveryState::DispatchFenced }) }];
        let steered: &[LoggedDelivery<'_>] = &[LoggedDelivery { sequence: 8, delivery: Some(Delivery { operation: 7, kind: "steer", state: DeliveryState::ExecutionObserved }) }];
        let completed = stop_is_final(Some(turn), written, own, 7, 9);
        let interrupted = stop_is_final(None, written, own, 7, 9);
        let pending = stop_is_final(None, written, fenced, 7, 9);
        let other = stop_is_final(None, written, steered, 7, 9);
        proof {
            assert(own@.len() == 2 && fenced@.len() == 1 && steered@.len() == 1);
            assert(!observes_interrupt(own@[0], 7, 9) && !observes_interrupt(fenced@[0], 7, 9) && !observes_interrupt(steered@[0], 7, 9));
            assert(observes_interrupt(own@[1], 7, 9) <==> sequence < 9 && operation == 7);
        }
        assert(completed == written && interrupted == (sequence < 9 && operation == 7) && !pending && !other); // checks final_stop_rule with turn_cancel_publication_client::a_pending_write_keeps_the_stop_open in turn_cancel_publication::a_pending_write_keeps_the_stop_open
    }

    pub fn a_completed_turn_keeps_its_message(turn: u64) {
        let missed = stop_end(Some(turn));
        let cancelled = stop_end(None);
        assert(missed == StopEnd::Missed && cancelled == StopEnd::Cancelled); // checks stop_end_rule with turn_cancel_publication_client::a_completed_turn_keeps_its_message in turn_cancel_publication::a_completed_turn_keeps_its_message
    }

    pub fn a_parked_stop_is_left_to_its_recovery(several: bool, parked: bool, rechecked: bool) {
        let published = stop_is_eligible(several, false, parked, rechecked);
        let recovered = stop_is_eligible(several, true, parked, rechecked);
        assert(published == (!several && !parked && !rechecked) && recovered == !several); // checks eligible_stop_rule with turn_cancel_publication_client::a_parked_stop_is_left_to_its_recovery in turn_cancel_publication::a_parked_stop_is_left_to_its_recovery
    }

    pub fn only_an_unchanged_open_stop_is_settled(in_progress: bool, same: bool, organization: bool, observed: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let person = if organization { None } else { Some("a") };
        let read = open_stop_holds(OpenStop { in_progress, same_as_read: Some(same), person, agent_created_at: "a", fenced_at: "a", observed_at: Some(observed) }, "a", "a", "a", 9);
        let published = open_stop_holds(OpenStop { in_progress, same_as_read: None, person, agent_created_at: "a", fenced_at: "a", observed_at: None }, "a", "a", "a", 9);
        let recreated = open_stop_holds(OpenStop { in_progress: true, same_as_read: None, person: Some("a"), agent_created_at: "b", fenced_at: "a", observed_at: None }, "a", "a", "a", 9);
        let refenced = open_stop_holds(OpenStop { in_progress: true, same_as_read: None, person: Some("a"), agent_created_at: "a", fenced_at: "b", observed_at: None }, "a", "a", "a", 9);
        let stranger = open_stop_holds(OpenStop { in_progress: true, same_as_read: None, person: Some("b"), agent_created_at: "a", fenced_at: "a", observed_at: None }, "a", "a", "a", 9);
        assert(read == (in_progress && same && !organization && observed < 9) && published == (in_progress && !organization) && !recreated && !refenced && !stranger); // checks open_stop_rule with turn_cancel_publication_client::only_an_unchanged_open_stop_is_settled in turn_cancel_publication::only_an_unchanged_open_stop_is_settled
    }

    pub fn a_stopped_message_was_sent_before_the_stop(ended: bool, completed: bool, recovery: bool, generation: u64, sequence: u64) {
        let stop = SentCommand { generation: 3, sequence: 9 };
        let running = stopped_message_holds(false, completed, recovery, Some(SentCommand { generation, sequence }), stop);
        let own = stopped_message_holds(ended, completed, recovery, Some(SentCommand { generation: 3, sequence: 8 }), stop);
        let unsent = stopped_message_holds(false, completed, recovery, None, stop);
        assert(running == (generation == 3 && sequence < 9) && own == (!ended || (recovery && completed)) && !unsent); // checks stopped_message_rule with turn_cancel_publication_client::a_stopped_message_was_sent_before_the_stop in turn_cancel_publication::a_stopped_message_was_sent_before_the_stop
    }

    pub fn a_recovery_holds_the_parent_first(held: bool) {
        let published = missed_stop_step(false, None);
        let first = missed_stop_step(true, None);
        let asked = missed_stop_step(true, Some(held));
        assert(published == MissedStop::Write && first == MissedStop::FenceParent && (asked == MissedStop::Write) == held && (asked == MissedStop::Conflict) == !held); // checks missed_stop_rule with turn_cancel_publication_client::a_recovery_holds_the_parent_first in turn_cancel_publication::a_recovery_holds_the_parent_first
    }
}
