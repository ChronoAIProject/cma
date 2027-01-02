verus! {

pub open spec fn prepared_publication_receipt_result(
    kind: MajorOpKind,
    current_fence: u64,
    original_key: &str,
    reply_fence: u64,
    reply_key: &str,
    accepted: bool,
) -> bool {
    accepted <==> (kind is ClaimPreparedSandbox
        && (reply_fence, reply_key@) == (current_fence, original_key@))
}

pub open spec fn prepared_rollback_read_result(
    kind: MajorOpKind, phase: OpExecPhase, allowed: bool,
) -> bool {
    (allowed ==> kind is ClaimPreparedSandbox)
        && (kind is ClaimPreparedSandbox ==> (allowed <==> phase is FencingRollback))
}

}
