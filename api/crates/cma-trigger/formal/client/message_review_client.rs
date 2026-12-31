use cma_trigger::message_review_rules::*;
use vstd::prelude::*;

verus! {

fn review(agent: &'static str, recorded: u32, delivery: RecordedDelivery) -> (review: MessageReview<'static>)
    ensures
        review.launch_owner@ == "person"@,
        review.agent_owner@ == "person"@,
        review.launch_agent@ == "agent-a"@,
        review.agent == agent,
        review.seen == 1,
        review.recorded == recorded,
        review.delivery == delivery,
{
    MessageReview {
        launch_owner: "person",
        agent_owner: "person",
        launch_agent: "agent-a",
        agent,
        seen: 1,
        recorded,
        delivery,
    }
}

pub fn check_follow_message() {
    proof {
        reveal_strlit("agent-a");
        reveal_strlit("agent-b");
    }
    let unclear = follow_message(review("agent-a", 2, RecordedDelivery::RecoveryRequired));
    assert(!unclear); // checks follow_message_rule with check_follow_message in message_review_cases::a_launch_follows_only_a_recorded_message_result
    let observed = follow_message(review("agent-a", 1, RecordedDelivery::ExecutionObserved));
    assert(observed);
    let failed = follow_message(review("agent-a", 1, RecordedDelivery::Failed));
    assert(failed);
    let written = follow_message(review("agent-a", 1, RecordedDelivery::WriteConfirmed));
    assert(!written);
    let again = follow_message(review("agent-a", 2, RecordedDelivery::WriteConfirmed));
    assert(again);
    assert("agent-a"@[6] != "agent-b"@[6]);
    let foreign = follow_message(review("agent-b", 1, RecordedDelivery::Completed));
    assert(!foreign);
}

pub fn check_walk_goes_on() {
    let short = walk_goes_on(31, 31, 32);
    assert(!short); // checks walk_goes_on_rule with check_walk_goes_on in message_review_cases::a_walk_goes_on_after_a_full_or_unfinished_batch
    let full = walk_goes_on(32, 32, 32);
    assert(full);
    let unfinished = walk_goes_on(31, 30, 32);
    assert(unfinished);
}

} // verus!
