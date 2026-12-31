use cma_operation_runner::agent_ownership::challenge_rules::{
    challenge_joins, challenge_reply, ChallengeReply,
};

verus! {

pub fn check_challenge_joins() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let peer = challenge_joins(0, "a", "b", false);
    let later = challenge_joins(1, "a", "b", false);
    let same = challenge_joins(0, "a", "a", false);
    let queued = challenge_joins(0, "a", "b", true);
    assert(peer && !later && !same && !queued); // checks challenge_joins_result with check_challenge_joins in challenge_renewal::a_challenge_joins_only_a_write_that_ends_in_time
}

pub fn check_challenge_reply() {
    let lease = challenge_reply(Ok(Some(2)), 1);
    let missing = challenge_reply(Ok(Some(1)), 1);
    let aborted = challenge_reply(Ok(None), 1);
    let failed = challenge_reply(Err(()), 1);
    assert(lease is Lease && missing is Unanswered && aborted is RetryAlone && failed is Refused); // checks challenge_reply_result with check_challenge_reply in challenge_renewal::one_write_answers_every_waiting_challenge
}

}
