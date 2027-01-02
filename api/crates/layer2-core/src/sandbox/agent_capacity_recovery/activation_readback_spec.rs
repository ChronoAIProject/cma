verus! {
pub open spec fn capacity_activation_readback_rule(
    exact: bool, control: bool, same_work: bool, same_target: bool, fence: u64, current_fence: u64,
    same_normalized_agent: bool, revision: u64, current_revision: u64, seq: u64, current_seq: u64,
    accepts: bool,
) -> bool {
    accepts == (exact || (control && same_work && same_target && fence == current_fence
        && same_normalized_agent && revision <= current_revision && seq <= current_seq))
}
}
