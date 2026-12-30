verus! {

pub open spec fn hierarchy_count_rule(parent: &str, selected: &str, count: u64, result: u64) -> bool {
    let contribution = if parent@ == selected@ { 1int } else { 0int };
    let total = count as int + contribution;
    &&& result as int <= total
    &&& (result == u64::MAX || result as int == total)
}

pub open spec fn hierarchy_status_rule(
    status: SandboxStatus, requested: Option<SandboxStatus>, exclude_retired: bool, result: bool,
) -> bool {
    let visible = status is Retired ==> !exclude_retired;
    result == (visible && (requested is None || requested->0 == status))
}

pub open spec fn hierarchy_owner_row_rule(
    owner: &str, requested_owner: &str, status: SandboxStatus, requested_status: Option<SandboxStatus>,
    exclude_retired: bool, result: bool,
) -> bool {
    let visible = !(exclude_retired && status is Retired);
    result == (owner@ == requested_owner@ && visible && (requested_status is Some ==> requested_status->0 == status))
}

}
