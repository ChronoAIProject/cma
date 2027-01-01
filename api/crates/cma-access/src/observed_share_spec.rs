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

}
