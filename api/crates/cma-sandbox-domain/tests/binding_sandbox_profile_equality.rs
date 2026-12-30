use cma_sandbox_contract::provider_selection::AgentProvider;
use cma_sandbox_domain::profiles::{
    EnvironmentVariable, ModelAccess, ProfileRef, SandboxProfileContent,
};
use cma_types::{ServiceId, WorkspaceProfileId};

#[test]
fn sandbox_profile_comparison_includes_capacity_and_retained_order() {
    let first = SandboxProfileContent {
        cpu_millis: 1000,
        memory_mib: 2048,
        runtime_image: None,
        service_scopes: vec![ServiceId::new("first"), ServiceId::new("second")],
        agent_provider: AgentProvider::Codex,
        model_access: ModelAccess::ChronoaiManaged,
        max_workspaces: 4,
        max_agents_per_workspace: 8,
        workspace_profiles: vec![ProfileRef::new(
            WorkspaceProfileId("wkp_original".to_owned()),
            2,
        )],
        software_install_commands: vec!["first".to_owned(), "second".to_owned()],
        environment_variables: vec![EnvironmentVariable {
            name: "EXAMPLE_MODE".to_owned(),
            value: "recorded".to_owned(),
        }],
    };
    assert_eq!(first, first.clone());
    let mut different = first.clone();
    different.memory_mib = 4096;
    assert_ne!(first, different);
    let mut different = first.clone();
    different.service_scopes.swap(0, 1);
    assert_ne!(first, different);
    let mut different = first.clone();
    different.workspace_profiles[0].revision += 1;
    assert_ne!(first, different);
    let mut different = first.clone();
    different.software_install_commands.swap(0, 1);
    assert_ne!(first, different);
    let mut different = first.clone();
    different.environment_variables[0].value = "changed".to_owned();
    assert_ne!(first, different);
}

#[test]
fn sandbox_snapshot_keeps_original_availability_and_profile() {
    use cma_sandbox_domain::profiles::{same_sandbox_profile_snapshot, SandboxProfileSnapshot};
    use cma_types::SandboxProfileId;
    use serde_json::json;

    let retained = json!({
        "id": "sbp_original", "revision": 7, "digest": "original",
        "content": {
            "cpu_millis": 1000, "memory_mib": 2048, "nyxid_services": ["first", "second"],
            "agent_provider": "codex", "model_access": "chronoai_managed", "max_workspaces": 4,
            "max_agents_per_workspace": 8, "workspace_profiles": [],
            "software_install_commands": [], "environment_variables": [],
        }
    });
    let current: SandboxProfileSnapshot = serde_json::from_value(retained.clone()).unwrap();
    assert_eq!(serde_json::to_value(&current).unwrap(), retained);
    assert_eq!(current, current.clone());
    assert!(same_sandbox_profile_snapshot(&current, &current.clone()));
    let changes: [fn(&mut SandboxProfileSnapshot); 6] = [
        |next| next.id = SandboxProfileId("sbp_other".into()),
        |next| next.revision += 1,
        |next| next.digest.push('x'),
        |next| next.always_on = Some(true),
        |next| next.always_on = Some(false),
        |next| next.content.service_scopes.reverse(),
    ];
    for change in changes {
        let mut next = current.clone();
        change(&mut next);
        assert_ne!(current, next);
        assert!(!same_sandbox_profile_snapshot(&current, &next));
    }
}
