verus! {

pub open spec fn challenge_joins_result(
    write_beyond_challenge_ns: i128, first: &str, agent: &str, queued: bool, joins: bool,
) -> bool {
    joins <==> write_beyond_challenge_ns <= 0 && first@ != agent@ && !queued
}

pub open spec fn peer_position_result(closed: bool, peers: usize, position: Option<usize>) -> bool {
    &&& (position is Some <==> !closed && peers < usize::MAX)
    &&& (position matches Some(at) ==> at == peers + 1)
}

pub open spec fn challenge_reply_result(
    committed: Result<Option<usize>, ()>, position: usize, reply: ChallengeReply,
) -> bool {
    &&& (reply is Lease <==> (committed matches Ok(Some(leases)) && position < leases))
    &&& (reply is RetryAlone <==> committed == Ok::<Option<usize>, ()>(None))
    &&& (reply is Refused <==> committed is Err)
}

}
