verus! {
// A selector identifies the resource by the ID of its own kind.
// A missing Agent cannot match any Agent ID. Sandbox scope ignores that field.
pub open spec fn covers_scope(selector: &ResourceSelector, scope: &ResourceScope) -> bool {
    match selector {
        ResourceSelector::Agent { agent_id } => scope.agent_id.is_some()
            && (scope.agent_id->Some_0).0@ == agent_id.0@,
        ResourceSelector::Sandbox { sandbox_id } => scope.sandbox_id.0@ == sandbox_id.0@,
    }
}
}
