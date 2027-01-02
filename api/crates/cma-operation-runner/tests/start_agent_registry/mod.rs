use cma_operation_runner::fenced_timeout::start_agent_registry::registry_owner_for_target;

#[test]
fn registry_resolve_keeps_only_the_configured_exact_task_owner() {
    let owner = String::from("task owner");
    let observed = Some(("agent-original", &owner));
    let exact = registry_owner_for_target(true, "agent-original", observed).unwrap();
    assert!(std::ptr::eq(exact, &owner));
    assert!(registry_owner_for_target(false, "agent-original", observed).is_none());
    assert!(registry_owner_for_target(true, "agent-replacement", observed).is_none());
    assert!(registry_owner_for_target::<String>(true, "agent-original", None).is_none());
}
