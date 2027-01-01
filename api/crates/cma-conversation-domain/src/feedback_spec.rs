verus! {

pub open spec fn feedback_version_rule(current: u64, next: Option<u64>) -> bool {
    let successor = current as int + 1;
    (next is Some) == (successor < 9_007_199_254_740_992int)
        && (next is Some ==> next->Some_0 == successor)
}

pub open spec fn vote_change_rule(
    current: Option<MessageVote>, requested: Option<MessageVote>, version: u64,
    plan: FeedbackVotePlan,
) -> bool {
    (plan is Keep) == (current == requested)
        && (plan is VersionExhausted) == (current != requested && version >= 9_007_199_254_740_991u64)
        && match plan {
            FeedbackVotePlan::Replace { version: next } => current != requested
                && next == version as int + 1 && next < 9_007_199_254_740_992u64,
            _ => true,
        }
}

pub open spec fn feedback_key_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
        || byte == 45 || byte == 46 || byte == 58 || byte == 95
}

pub open spec fn feedback_request_valid(request: &FeedbackReasonRequest) -> bool {
    let key = vstd::utf8::encode_utf8(request.request_id@);
    &&& request.comment@.len() <= 500
    &&& 1 <= key.len() <= 128
    &&& forall |i: int| 0 <= i < key.len() ==> feedback_key_byte(#[trigger] key[i])
    &&& request.reasons@.len() <= 6
    &&& request.reasons@.no_duplicates()
}

pub open spec fn feedback_request_rule(request: &FeedbackReasonRequest, valid: bool) -> bool {
    valid == feedback_request_valid(request)
}

pub open spec fn feedback_reason_order_rule(
    left: &[FeedbackReason], right: &[FeedbackReason], same: bool,
) -> bool {
    same == (left@ =~= right@)
}

pub open spec fn feedback_reason_plan_rule(
    vote: Option<MessageVote>, version: u64, previous: Option<&FeedbackReasonRequest>,
    request: &FeedbackReasonRequest, plan: FeedbackReasonPlan,
) -> bool {
    let down = vote == Some(MessageVote::Down);
    let exact_replay = previous is Some && {
        let retained = previous->Some_0;
        retained.request_id@ == request.request_id@
            && retained.expected_version == request.expected_version
            && retained.comment@ == request.comment@
            && retained.reasons@ =~= request.reasons@
            && version as int - request.expected_version as int == 1
    };
    let fresh = request.expected_version == version && !(previous is Some
        && (previous->Some_0).request_id@ == request.request_id@);
    if !feedback_request_valid(request) {
        plan is Invalid
    } else if !down || !(exact_replay || fresh) {
        plan is Conflict
    } else if exact_replay {
        plan is Replay
    } else {
        match plan {
            FeedbackReasonPlan::Replace { version: next } => next as int - version as int == 1
                && next <= 9_007_199_254_740_991u64,
            FeedbackReasonPlan::VersionExhausted => version >= 9_007_199_254_740_991u64,
            _ => false,
        }
    }
}

pub open spec fn vote_direction_rule(vote: MessageVote, up: bool) -> bool {
    match vote {
        MessageVote::Up => up,
        MessageVote::Down => !up,
    }
}

}
