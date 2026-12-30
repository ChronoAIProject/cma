use cma_types::ServiceId;

use super::*;

#[test]
fn binding_requires_delivery_for_the_current_scope_generation() {
    let mut observed = RepositoryBindingObservations {
        runtime_generation: Some(1),
        scope_runtime_matches: Some(true),
        operation_in_flight: false,
        sandbox_valid: true,
        managed: true,
        credential_valid: true,
        delivered: true,
        pending: false,
        current_generation: Some(2),
        generation_floor: 0,
        key_generation: 2,
        rotation_needed: false,
    };
    let unselected = binding(Some(1), SandboxStatus::Active, &observed, None);
    assert!(matches!(unselected.state, GitHubBindingState::Unselected));
    assert_eq!(
        serde_json::to_value(unselected).unwrap(),
        serde_json::json!({"state": "unselected"})
    );

    let selection = ConnectionBindingSelection {
        service: ServiceId::new(GITHUB_SERVICE),
        connection_id: "exact-choice".into(),
        in_scope: true,
        revision: 1,
    };
    observed.generation_floor = 3;
    observed.key_generation = 3;
    observed.rotation_needed = true;
    let applying = binding(Some(1), SandboxStatus::Active, &observed, Some(&selection));
    assert!(matches!(applying.state, GitHubBindingState::Applying));
    assert_eq!(
        applying.pending_connection_id.as_deref(),
        Some("exact-choice")
    );
    assert!(applying.applied_connection_id.is_none());
    assert_eq!(
        serde_json::to_value(applying).unwrap(),
        serde_json::json!({
            "state": "applying",
            "pending_connection_id": "exact-choice",
            "scope_revision": 1,
        })
    );

    observed.key_generation = 4;
    observed.pending = true;
    assert!(matches!(
        binding(Some(1), SandboxStatus::Active, &observed, Some(&selection)).state,
        GitHubBindingState::Applying
    ));
    observed.pending = false;
    observed.rotation_needed = false;
    observed.current_generation = Some(4);
    let applied = binding(Some(1), SandboxStatus::Active, &observed, Some(&selection));
    assert!(matches!(applied.state, GitHubBindingState::Applied));
    assert_eq!(
        applied.applied_connection_id.as_deref(),
        Some("exact-choice")
    );
    assert_eq!(applied.credential_generation, Some(4));
    assert_eq!(applied.scope_revision, Some(1));
    assert!(applied.pending_connection_id.is_none());
    assert_eq!(
        serde_json::to_value(applied).unwrap(),
        serde_json::json!({
            "state": "applied",
            "applied_connection_id": "exact-choice",
            "scope_revision": 1,
            "credential_generation": 4,
        })
    );

    let other_service = ConnectionBindingSelection {
        service: ServiceId::new("another-service"),
        connection_id: selection.connection_id.clone(),
        ..selection
    };
    assert_eq!(
        serde_json::to_value(binding(
            Some(1),
            SandboxStatus::Active,
            &observed,
            Some(&other_service)
        ))
        .unwrap(),
        serde_json::json!({"state": "unselected"})
    );

    for refused in [
        RepositoryBindingObservations {
            runtime_generation: Some(2),
            ..observed
        },
        RepositoryBindingObservations {
            scope_runtime_matches: Some(false),
            ..observed
        },
        RepositoryBindingObservations {
            operation_in_flight: true,
            ..observed
        },
        RepositoryBindingObservations {
            sandbox_valid: false,
            ..observed
        },
        RepositoryBindingObservations {
            managed: false,
            ..observed
        },
        RepositoryBindingObservations {
            credential_valid: false,
            ..observed
        },
        RepositoryBindingObservations {
            key_generation: 5,
            ..observed
        },
        RepositoryBindingObservations {
            delivered: false,
            ..observed
        },
    ] {
        assert_eq!(
            serde_json::to_value(binding(
                Some(1),
                SandboxStatus::Active,
                &refused,
                Some(&selection)
            ))
            .unwrap(),
            serde_json::json!({"state": "unknown"})
        );
    }
    let unknown = binding(Some(1), SandboxStatus::Paused, &observed, Some(&selection));
    assert!(matches!(unknown.state, GitHubBindingState::Unknown));
    assert_eq!(
        serde_json::to_value(unknown).unwrap(),
        serde_json::json!({"state": "unknown"})
    );
}
