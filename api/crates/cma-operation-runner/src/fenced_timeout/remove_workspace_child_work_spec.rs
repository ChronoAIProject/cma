verus! {

pub open spec fn claimed_removal_child_work_settled_result(
    operation: Option<&ActiveOpLease>,
    cleanup_debt: usize,
    cleanup_not_before: Option<&str>,
    last_skill: Option<RemovalSkillStatus>,
    settled: bool,
) -> bool {
    settled <==> operation is None && cleanup_debt == 0 && cleanup_not_before is None
        && !(last_skill matches Some(status) && status is Pending)
}

}
