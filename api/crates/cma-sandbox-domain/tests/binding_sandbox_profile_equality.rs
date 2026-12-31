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

#[test]
fn sandbox_profile_environment_preserves_reserved_name_precedence() {
    use cma_sandbox_contract::agent_provider::SERVICE_CREDENTIAL_ENVIRONMENT_NAMES;
    use cma_sandbox_domain::profiles::ProfileCapacityBounds;

    let mut profile: SandboxProfileContent = serde_json::from_value(serde_json::json!({
        "cpu_millis": 1000, "memory_mib": 2048, "nyxid_services": [],
        "agent_provider": "codex", "model_access": "chronoai_managed", "max_workspaces": 4,
        "max_agents_per_workspace": 8, "workspace_profiles": [],
        "software_install_commands": [], "environment_variables": [],
    }))
    .unwrap();
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 500,
        max_cpu_millis: 2000,
        min_memory_mib: 1024,
        max_memory_mib: 4096,
    };
    let provider_names = AgentProvider::Codex.reserved_environment_names();
    let reserved = [
        "",
        "1NAME",
        "é",
        "Mixed",
        "PATH",
        "HOME",
        "CHRONO_",
        "CHRONO_EXAMPLE",
    ];
    for name in reserved
        .into_iter()
        .chain(SERVICE_CREDENTIAL_ENVIRONMENT_NAMES.iter().copied())
        .chain(provider_names.iter().copied())
    {
        profile.environment_variables = vec![EnvironmentVariable {
            name: name.to_owned(),
            value: "\0".to_owned(),
        }];
        let error = profile.validate(bounds).unwrap_err();
        assert_eq!(error.code, "reserved_environment_variable", "{name:?}");
        assert_eq!(error.field, "environment_variables.name");
    }
    profile.environment_variables[0].name = "CHRONOLOGY_1".into();
    let error = profile.validate(bounds).unwrap_err();
    assert_eq!(error.code, "invalid_environment_value");
    assert_eq!(error.field, "environment_variables.value");

    profile.environment_variables[0].value = "réglage".into();
    assert!(profile.validate(bounds).is_ok());
    profile
        .environment_variables
        .push(profile.environment_variables[0].clone());
    assert_eq!(
        profile.validate(bounds).unwrap_err().code,
        "duplicate_environment_variable"
    );
    profile.environment_variables[1].value = "\0".into();
    assert_eq!(
        profile.validate(bounds).unwrap_err().code,
        "invalid_environment_value"
    );
}
