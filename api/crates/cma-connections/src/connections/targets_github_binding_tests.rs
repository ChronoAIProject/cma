use layer2_core::{
    sandbox::{
        RuntimeBinding, SandboxCredentialAuthority, SandboxCredentialSource,
        SandboxCredentialState, SandboxServiceScopeRevision, SandboxSignInState,
        ServiceConnectionSelection,
    },
    ServiceId, SubjectId,
};

use super::*;
use crate::{rules::BindingSandbox, ConnectionCredentialKind};

fn eligible_binding(credential: &SandboxCredentialState, active: bool) -> GitHubBindingFacts {
    project_binding(
        credential,
        BindingSandbox {
            runtime_matches: true,
            operation_in_flight: false,
            valid: true,
        },
        active,
    )
}

fn project_binding(
    credential: &SandboxCredentialState,
    sandbox: BindingSandbox,
    active: bool,
) -> GitHubBindingFacts {
    let observed = RepositoryBindingObservations {
        runtime_generation: Some(1),
        scope_runtime_matches: Some(sandbox.runtime_matches),
        operation_in_flight: sandbox.operation_in_flight,
        sandbox_valid: sandbox.valid,
        credential_valid: credential.validate(),
        delivered: credential.delivered,
        pending: credential.pending.is_some(),
        current_generation: credential.current.as_ref().map(|row| row.generation),
        generation_floor: credential.service_access_generation_floor(),
        key_generation: credential.key_generation,
    };
    let selection = credential
        .selected_connection()
        .map(|selection| ConnectionBindingSelection {
            service: selection.service.clone(),
            connection_id: selection.connection_id.clone(),
            in_scope: selection.matches_scope(&credential.effective_reaches()),
            revision: credential
                .service_scope
                .as_ref()
                .map_or(0, |scope| scope.revision),
        });
    let status = if active {
        SandboxStatus::Active
    } else {
        SandboxStatus::Paused
    };
    binding(
        Some(1),
        status,
        ConnectionCredentialKind::Managed,
        &observed,
        selection.as_ref(),
    )
}

#[test]
fn binding_requires_delivery_for_the_current_scope_generation() {
    let services = vec![ServiceId::new(GITHUB_SERVICE)];
    let time = "2026-01-01T00:00:00Z";
    let authority = SandboxCredentialAuthority {
        generation: 2,
        provider_key_id: "key".into(),
        provider_state_version: 1,
        issued_at: time.into(),
        expires_at: "2026-01-02T00:00:00Z".into(),
        grant_fingerprint: "a".repeat(64),
    };
    let mut credential = SandboxCredentialState {
        source: SandboxCredentialSource::Managed,
        reaches: services.clone(),
        service_grants: Vec::new(),
        service_scope: None,
        key_generation: 2,
        delivered: true,
        current: Some(authority.clone()),
        pending: None,
        revoke_debt: Vec::new(),
        sign_in: SandboxSignInState::NotRequired,
    };
    let unselected = eligible_binding(&credential, true);
    assert!(matches!(unselected.state, GitHubBindingState::Unselected));
    assert_eq!(
        serde_json::to_value(unselected).unwrap(),
        serde_json::json!({"state": "unselected"})
    );
    credential.service_scope = Some(SandboxServiceScopeRevision {
        revision: 1,
        services,
        connection: Some(ServiceConnectionSelection {
            service: ServiceId::new(GITHUB_SERVICE),
            connection_id: "exact-choice".into(),
        }),
        authorized_by: SubjectId::new("owner"),
        authorized_at: time.into(),
        credential_generation_floor: 3,
        runtime: RuntimeBinding {
            runtime_id: "runtime".into(),
            runtime_version: "1".into(),
            provision_generation: Some(1),
            boot_id: None,
            bound_at: time.into(),
        },
        runtime_services: credential.reaches.clone(),
    });
    credential.key_generation = 3;
    let applying = eligible_binding(&credential, true);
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

    credential.key_generation = 4;
    credential.pending = Some(SandboxCredentialAuthority {
        generation: 4,
        ..authority
    });
    assert!(matches!(
        eligible_binding(&credential, true).state,
        GitHubBindingState::Applying
    ));
    credential.current = credential.pending.take();
    let applied = eligible_binding(&credential, true);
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

    let mut other_service = credential.clone();
    let scope = other_service.service_scope.as_mut().unwrap();
    let selected = scope.connection.as_mut().unwrap();
    selected.service = ServiceId::new("another-service");
    scope.services.push(selected.service.clone());
    assert!(other_service.validate());
    assert_eq!(
        serde_json::to_value(eligible_binding(&other_service, true)).unwrap(),
        serde_json::json!({"state": "unselected"})
    );

    for sandbox in [
        BindingSandbox {
            runtime_matches: false,
            operation_in_flight: false,
            valid: true,
        },
        BindingSandbox {
            runtime_matches: true,
            operation_in_flight: true,
            valid: true,
        },
        BindingSandbox {
            runtime_matches: true,
            operation_in_flight: false,
            valid: false,
        },
    ] {
        assert_eq!(
            serde_json::to_value(project_binding(&credential, sandbox, true)).unwrap(),
            serde_json::json!({"state": "unknown"})
        );
    }

    let unknown = eligible_binding(&credential, false);
    assert!(matches!(unknown.state, GitHubBindingState::Unknown));
    assert_eq!(
        serde_json::to_value(unknown).unwrap(),
        serde_json::json!({"state": "unknown"})
    );
    credential.key_generation = 5;
    assert!(matches!(
        eligible_binding(&credential, true).state,
        GitHubBindingState::Unknown
    ));
    credential.delivered = false;
    assert!(matches!(
        eligible_binding(&credential, true).state,
        GitHubBindingState::Unknown
    ));
}
