verus! {

pub open spec fn has_result(delivery: RecordedDelivery) -> bool {
    delivery is ExecutionObserved || delivery is Completed || delivery is Failed
}

pub open spec fn follow_message_rule(review: MessageReview, follows: bool) -> bool {
    let same_message = review.launch_owner@ == review.agent_owner@ && review.launch_agent@
        == review.agent@;
    let newer = review.recorded > review.seen;
    let same = review.recorded == review.seen;
    follows == (same_message && !(review.delivery is RecoveryRequired) && (newer || (same
        && has_result(review.delivery))))
}

pub open spec fn walk_goes_on_rule(read: usize, passed: usize, batch: u16, more: bool) -> bool {
    !more == (read < batch && passed >= read)
}

} // verus!
