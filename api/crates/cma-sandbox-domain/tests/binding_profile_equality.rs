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

#[test]
fn sender_context_requires_the_exact_honoured_field() {
    let mut original = profile();
    original.honoured = vec![
        "Environment.verified_sender_context".into(),
        "environment.verified_sender_context ".into(),
    ];
    assert!(!original.verified_sender_context_enabled());
    original
        .refused
        .push(cma_sandbox_domain::binding::profile::BindingFieldRefusal {
            field: "environment.verified_sender_context".into(),
            reason: "refused".into(),
        });
    assert!(!original.verified_sender_context_enabled());
    original
        .honoured
        .push("environment.verified_sender_context".into());
    assert!(original.verified_sender_context_enabled());
}

#[test]
fn pinned_runtime_configuration_uses_only_exact_runtime_fields() {
    use cma_sandbox_domain::binding::profile::{
        same_retained_runtime_configuration, SessionAffinity,
    };
    use cma_types::SubjectId;

    let original = profile();
    let mut changed = original.clone();
    changed.name = "different metadata".into();
    changed.profile_digest = "different profile digest".into();
    changed.queue_lifetime_seconds = Some(20);
    changed.honoured.push("another negotiated field".into());
    assert!(same_retained_runtime_configuration(&original, &changed));

    changed.organization_owned = !original.organization_owned;
    assert!(!same_retained_runtime_configuration(&original, &changed));
    changed.organization_owned = original.organization_owned;
    changed.owner = SubjectId("different".into());
    assert!(!same_retained_runtime_configuration(&original, &changed));
    changed.owner = original.owner.clone();
    changed.session_affinity = SessionAffinity::SourceUser;
    assert!(!same_retained_runtime_configuration(&original, &changed));
    changed.session_affinity = original.session_affinity;
    changed.agent.system_prompt = "different runtime behavior".into();
    assert!(!same_retained_runtime_configuration(&original, &changed));
    changed.agent = original.agent.clone();
    changed.environment = None;
    assert!(!same_retained_runtime_configuration(&original, &changed));
}

#[test]
fn first_changed_skill_requires_the_entire_original_list() {
    use cma_sandbox_domain::binding::profile::first_retained_skill_update;
    use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
    use cma_types::SkillId;

    let mut original = profile();
    original.agent.skills = vec![
        SkillRef {
            source: SkillSource::Ornn,
            id: SkillId("first".into()),
            version: None,
        },
        SkillRef {
            source: SkillSource::Ornn,
            id: SkillId("second".into()),
            version: Some("v1".into()),
        },
    ];
    assert_eq!(first_retained_skill_update(&original, &original), None);

    let mut changed = original.clone();
    changed.agent.skills[0].version = Some(String::new());
    changed.agent.skills[1].version = Some("v2".into());
    assert_eq!(
        first_retained_skill_update(&original, &changed),
        Some(("first".into(), String::new(), String::new())),
    );

    changed.agent.skills[1].id = SkillId("foreign".into());
    assert_eq!(first_retained_skill_update(&original, &changed), None);
    changed.agent.skills[1].id = original.agent.skills[1].id.clone();
    changed.agent.skills[0].version = None;
    assert_eq!(
        first_retained_skill_update(&original, &changed),
        Some(("second".into(), "v1".into(), "v2".into())),
    );
    changed.agent.system_prompt = "new settings".into();
    assert_eq!(first_retained_skill_update(&original, &changed), None);
}

#[test]
fn negotiation_refusal_preserves_original_rows_and_exact_text() {
    let mut original = profile();
    let before = original.refused.clone();
    original.refuse("field with spaces", "requested reason");
    original.refuse("field with spaces", "another reason".to_owned());
    assert_eq!(&original.refused[..before.len()], &before);
    assert_eq!(original.refused.len(), before.len() + 2);
    assert_eq!(original.refused[before.len()].field, "field with spaces");
    assert_eq!(original.refused[before.len()].reason, "requested reason");
    assert_eq!(
        original.refused[before.len() + 1].field,
        "field with spaces"
    );
    assert_eq!(original.refused[before.len() + 1].reason, "another reason");
}

#[test]
fn baseline_services_keep_existing_grants_and_exclude_provider_routes() {
    use cma_types::ServiceId;

    let mut original = profile();
    let environment = original.environment.as_mut().unwrap();
    let routes = environment.sandbox.agent_provider.connection_services();
    environment.sandbox.service_scopes = vec![
        ServiceId("z-service".into()),
        ServiceId(routes.managed.into()),
        ServiceId("z-service".into()),
    ];
    environment.include_baseline_services(vec![
        ServiceId(routes.managed.into()),
        ServiceId(routes.legacy_managed.into()),
        ServiceId(routes.subscription.into()),
        ServiceId("a-service".into()),
        ServiceId("z-service".into()),
    ]);
    let retained: Vec<_> = environment
        .sandbox
        .service_scopes
        .iter()
        .map(ServiceId::as_str)
        .collect();
    assert_eq!(retained, ["a-service", routes.managed, "z-service"]);
    environment.include_baseline_services(vec![
        ServiceId("é".into()),
        ServiceId("a".into()),
        ServiceId("a".into()),
        ServiceId(routes.subscription.into()),
    ]);
    let expected = ["a", "a-service", routes.managed, "z-service", "é"];
    assert!(environment
        .sandbox
        .service_scopes
        .iter()
        .map(ServiceId::as_str)
        .eq(expected));
    environment.include_baseline_services(Vec::new());
    assert!(environment
        .sandbox
        .service_scopes
        .iter()
        .map(ServiceId::as_str)
        .eq(expected));
}
