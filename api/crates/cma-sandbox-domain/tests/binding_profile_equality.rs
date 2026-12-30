use cma_sandbox_domain::binding::profile::{
    same_binding_environment, same_binding_negotiation, BindingEnvironmentPlan,
    BindingFieldRefusal, BindingProfilePlan,
};

fn profile() -> BindingProfilePlan {
    serde_json::from_value(serde_json::json!({
        "owner": "sub_example",
        "name": "profile",
        "profile_digest": "profile-digest",
        "environment": {
            "sandbox": {
                "cpu_millis": 1000,
                "memory_mib": 2048,
                "agent_provider": "codex",
                "model_access": "chronoai_managed",
                "max_workspaces": 4,
                "max_agents_per_workspace": 8
            },
            "workspace": {
                "location": {"type": "directory", "name": "project"},
                "name": "project"
            }
        },
        "agent": {"thinking_effort": "high", "permission_level": "guarded"},
        "honoured": ["workspaces", "skills"],
        "refused": [{"field": "legacy", "reason": "unavailable"}]
    }))
    .unwrap()
}

#[test]
fn binding_profile_compares_exact_nested_environment() {
    let original = profile();
    assert_eq!(original, original.clone());
    let mut changed = original.clone();
    changed.environment.as_mut().unwrap().sandbox.memory_mib = 4096;
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.environment.as_mut().unwrap().workspace.name = "different".to_owned();
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.configuration_digest = Some(String::new());
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.organization_owned = true;
    assert_ne!(original, changed);

    let env = original.environment.as_ref().unwrap();
    let keep_alive = BindingEnvironmentPlan {
        always_keep_alive: true,
        ..env.clone()
    };
    assert!(same_binding_environment(env, env));
    assert!(!same_binding_environment(env, &keep_alive));
}

#[test]
fn binding_negotiation_keeps_order_and_exact_fields() {
    let original = profile();
    let mut changed = original.clone();
    changed.honoured.swap(0, 1);
    assert_ne!(original, changed);
    let wrong_refusal = BindingFieldRefusal {
        field: "legacy".to_owned(),
        reason: "already present".to_owned(),
    };
    assert!(!same_binding_negotiation(
        &original.honoured,
        &original.honoured,
        &original.refused,
        &[wrong_refusal],
    ));
}
