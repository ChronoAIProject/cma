use cma_core_store::agent_commands::queued_cancellation::rules::{
    lane_covers_source, next_attempt, prior_observation_holds, receipt_order, receipt_place, same_intent,
    source_superseded, withdrawal_observation, AttemptEnd, NextAttempt, Observation,
};
use vstd::prelude::*;

verus! {
    pub fn a_receipt_answers_only_its_own_request() {
        let same = same_intent("first", "first");
        let other = same_intent("first", "other");
        proof { reveal_strlit("first"); reveal_strlit("other"); assert("first"@[0] != "other"@[0]); }
        assert(same && !other); // checks same_intent_rule with queued_cancellation_client::a_receipt_answers_only_its_own_request in queued_cancellation::a_receipt_answers_only_its_own_request
    }

    pub fn only_a_replay_in_a_turn_compares_one_revision_back(current: bool, retained: bool, in_turn: bool, stored: u64) {
        let seen = withdrawal_observation(current, retained, in_turn, 7, stored);
        assert(seen == if current { Observation::Current } else if retained && in_turn && stored == 8 { Observation::ComparePrior(7) } else { Observation::Stale }); // checks withdrawal_observation_rule with queued_cancellation_client::only_a_replay_in_a_turn_compares_one_revision_back in queued_cancellation::only_a_replay_in_a_turn_compares_one_revision_back
    }

    pub fn the_earlier_agent_must_be_the_observed_one(same_agent: bool, observation: bool) {
        let holds = prior_observation_holds(same_agent, observation);
        assert(holds == (same_agent && observation)); // checks prior_observation_rule with queued_cancellation_client::the_earlier_agent_must_be_the_observed_one in queued_cancellation::the_earlier_agent_must_be_the_observed_one
    }

    pub fn only_a_later_message_is_superseded(stored: u64) {
        let superseded = source_superseded(5, stored);
        assert(superseded <==> stored > 5); // checks source_superseded_rule with queued_cancellation_client::only_a_later_message_is_superseded in queued_cancellation::only_a_later_message_is_superseded
    }

    pub fn the_lane_has_given_out_the_message_order(last_order: u64) {
        let covers = lane_covers_source(last_order, 4);
        assert(covers <==> last_order >= 4); // checks lane_covers_source_rule with queued_cancellation_client::the_lane_has_given_out_the_message_order in queued_cancellation::the_lane_has_given_out_the_message_order
    }

    pub fn the_receipt_takes_the_next_order() {
        let next = receipt_order(6);
        let last = receipt_order(0x7fff_ffff_ffff_fffe);
        let beyond = receipt_order(0x7fff_ffff_ffff_ffff);
        assert(next == Some(7u64) && last == Some(0x7fff_ffff_ffff_ffffu64) && beyond == None::<u64>); // checks receipt_order_rule with queued_cancellation_client::the_receipt_takes_the_next_order in queued_cancellation::the_receipt_takes_the_next_order
    }

    pub fn a_receipt_follows_its_message_and_names_the_earlier_revision() {
        let found = receipt_place(3, 9);
        let unwritten = receipt_place(3, 0);
        let order_beyond = receipt_place(0x8000_0000_0000_0000, 9);
        let revision_beyond = receipt_place(3, 0x8000_0000_0000_0001);
        assert(found is Some && found->0.after_order == 3 && found->0.source_revision == 8 && unwritten is None && order_beyond is None && revision_beyond is None); // checks receipt_place_rule with queued_cancellation_client::a_receipt_follows_its_message_and_names_the_earlier_revision in queued_cancellation::a_receipt_follows_its_message_and_names_the_earlier_revision
    }

    pub fn an_uncertain_commit_is_never_repeated(transient: bool, duplicate: bool) {
        let driver = next_attempt(AttemptEnd::Driver { transient, duplicate });
        let aborted = next_attempt(AttemptEnd::CommitAborted);
        let uncertain = next_attempt(AttemptEnd::CommitUncertain);
        assert(driver == (if transient || duplicate { NextAttempt::AfterYield } else { NextAttempt::Unavailable }) && aborted == NextAttempt::AtOnce && uncertain == NextAttempt::Unavailable); // checks edit_attempt_rule with queued_cancellation_client::an_uncertain_commit_is_never_repeated in queued_cancellation::an_uncertain_commit_is_never_repeated
    }
}
