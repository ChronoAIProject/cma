use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn feedback_comment_rule(comment: &str, fits: bool) -> bool {
    fits <==> comment@.len() <= 500
}

pub open spec fn feedback_id_byte(byte: u8) -> bool {
    ||| 0x61 <= byte <= 0x7a
    ||| 0x41 <= byte <= 0x5a
    ||| 0x30 <= byte <= 0x39
    ||| byte == 0x2d || byte == 0x5f || byte == 0x2e || byte == 0x3a
}

pub open spec fn feedback_request_id_rule(value: &str, valid: bool) -> bool {
    let bytes = value.spec_bytes();
    valid <==> 0 < bytes.len() <= 128
        && forall |i: int| 0 <= i < bytes.len() ==> feedback_id_byte(#[trigger] bytes[i])
}

pub open spec fn distinct_reasons(reasons: Seq<FeedbackReason>) -> bool {
    forall |i: int, j: int| 0 <= i < j < reasons.len() ==> #[trigger] reasons[i] != #[trigger] reasons[j]
}

pub open spec fn feedback_reasons_rule(reasons: Seq<FeedbackReason>, distinct: bool) -> bool {
    distinct <==> reasons.len() <= 6 && distinct_reasons(reasons)
}

pub open spec fn same_feedback_reason_rule(left: FeedbackReason, right: FeedbackReason, same: bool) -> bool {
    same <==> left == right
}

/// The largest integer that JSON readers keep exact, two to the power 53 minus one.
pub open spec fn feedback_version_limit() -> int {
    0x1f_ffff_ffff_ffff
}

pub open spec fn feedback_next_version_rule(version: u64, next: Option<u64>) -> bool {
    match next {
        Some(next) => next == version + 1 && next <= feedback_version_limit(),
        None => version >= feedback_version_limit(),
    }
}

pub open spec fn feedback_reason_step_rule(
    vote: Option<MessageVote>, version: u64, expected: u64, same_request: bool, same_request_id: bool,
    step: FeedbackReasonStep,
) -> bool {
    let down = vote == Some(MessageVote::Down);
    let current = down && version == expected && !same_request_id;
    &&& step is Replay <==> down && same_request && version == expected + 1
    &&& step is Exhausted <==> current && version >= feedback_version_limit()
    &&& step is Save <==> current && version < feedback_version_limit()
    &&& step matches FeedbackReasonStep::Save(next) ==> next == version + 1
}

}
