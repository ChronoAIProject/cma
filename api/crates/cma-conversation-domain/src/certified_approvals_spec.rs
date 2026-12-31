verus! {

pub open spec fn refuted_approval_rule(open: u64, last: Option<LastApproval>, refuted: bool) -> bool {
    let kept = last is None || !last->Some_0.same_approval
        || (last->Some_0.requested && last->Some_0.sequence == open);
    !refuted <==> kept
}

pub open spec fn approval_wait_rule(open: bool, closed: bool, last_requested: bool, wait: ApprovalWait) -> bool {
    &&& wait is Waits <==> open
    &&& wait is Refuse <==> !open && !closed && last_requested
}

}
