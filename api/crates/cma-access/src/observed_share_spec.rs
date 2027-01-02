verus! {

pub open spec fn observed_share_scope_rule(
    row_sandbox: &SandboxId,
    selector: &ResourceSelector,
    scope: &ResourceScope,
    visible: bool,
) -> bool {
    visible == (row_sandbox.0@ == scope.sandbox_id.0@ && match selector {
        ResourceSelector::Agent { agent_id } =>
            scope.agent_id matches Some(target) && target.0@ == agent_id.0@,
        ResourceSelector::Sandbox { sandbox_id } => sandbox_id.0@ == scope.sandbox_id.0@,
    })
}


pub open spec fn observed_share_positions_prefix(
    rows: Seq<(SandboxId, ResourceShare)>, scope: &ResourceScope,
    end: nat,
) -> Seq<usize>
    recommends end <= rows.len(),
    decreases end,
{
    if end == 0 {
        seq![]
    } else {
        let index = (end - 1) as int;
        let retained = observed_share_positions_prefix(rows, scope, index as nat);
        if observed_share_scope_rule(&rows[index].0, &rows[index].1.selector, scope, true) {
            retained.push(index as usize)
        } else {
            retained
        }
    }
}


pub open spec fn observed_share_positions_rule(
    rows: Seq<(SandboxId, ResourceShare)>, scope: &ResourceScope, positions: Seq<usize>,
) -> bool {
    positions == observed_share_positions_prefix(rows, scope, rows.len())
}

}
