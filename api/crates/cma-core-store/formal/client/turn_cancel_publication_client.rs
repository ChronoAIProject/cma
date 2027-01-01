use cma_core_store::agent_commands::turn_cancel_publication::rules::{
    entry_ends_turn, missed_stop_step, open_stop_holds, publication_closes_stop, stop_is_eligible, stop_is_final,
    stopped_message_holds, MissedStop, OpenStop, PublishedEnd, SentCommand,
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

    pub fn a_pending_write_keeps_the_stop_open(written: bool, observed: bool) {
        let completed = stop_is_final(true, written, observed);
        let interrupted = stop_is_final(false, written, observed);
        assert(completed == written && interrupted == observed); // checks final_stop_rule with turn_cancel_publication_client::a_pending_write_keeps_the_stop_open in turn_cancel_publication::a_pending_write_keeps_the_stop_open
    }

    pub fn a_parked_stop_is_left_to_its_recovery(several: bool, parked: bool, rechecked: bool) {
        let published = stop_is_eligible(several, false, parked, rechecked);
        let recovered = stop_is_eligible(several, true, parked, rechecked);
        assert(published == (!several && !parked && !rechecked) && recovered == !several); // checks eligible_stop_rule with turn_cancel_publication_client::a_parked_stop_is_left_to_its_recovery in turn_cancel_publication::a_parked_stop_is_left_to_its_recovery
    }

    pub fn only_an_unchanged_open_stop_is_settled(in_progress: bool, same: bool, same_owner: bool, observed: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let read = open_stop_holds(OpenStop { in_progress, same_as_read: Some(same), same_owner, agent_created_at: "a", fenced_at: "a", observed_at: Some(observed) }, "a", "a", 9);
        let published = open_stop_holds(OpenStop { in_progress, same_as_read: None, same_owner, agent_created_at: "a", fenced_at: "a", observed_at: None }, "a", "a", 9);
        let recreated = open_stop_holds(OpenStop { in_progress: true, same_as_read: None, same_owner: true, agent_created_at: "b", fenced_at: "a", observed_at: None }, "a", "a", 9);
        let refenced = open_stop_holds(OpenStop { in_progress: true, same_as_read: None, same_owner: true, agent_created_at: "a", fenced_at: "b", observed_at: None }, "a", "a", 9);
        assert(read == (in_progress && same && same_owner && observed < 9) && published == (in_progress && same_owner) && !recreated && !refenced); // checks open_stop_rule with turn_cancel_publication_client::only_an_unchanged_open_stop_is_settled in turn_cancel_publication::only_an_unchanged_open_stop_is_settled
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
