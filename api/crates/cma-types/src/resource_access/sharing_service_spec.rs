verus! {
// Target conversion preserves the resource kind and exact identifier.
pub open spec fn selected_target(selector: &ResourceSelector, target: ResourceTarget) -> bool {
    match (selector, target) {
        (ResourceSelector::Agent { agent_id }, ResourceTarget::Agent { agent_id: out }) =>
            agent_id.0@ == out.0@,
        (ResourceSelector::Sandbox { sandbox_id }, ResourceTarget::Sandbox { sandbox_id: out }) =>
            sandbox_id.0@ == out.0@,
        _ => false,
    }
}
}
