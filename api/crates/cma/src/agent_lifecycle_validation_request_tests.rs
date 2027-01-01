//! Use the original Layer 1 DTO at the Agent validation boundary.

use super::{
    connection_error, validate_request, AgentLifecycleCreateRequest,
    AgentLifecycleProvisioningError,
};
use layer2_core::sandbox::SandboxCredentialPrerequisiteError;
use layer2_core::ServiceId;
use serde_json::json;

#[test]
fn request_refuses_in_the_existing_order() {
    let request: AgentLifecycleCreateRequest = serde_json::from_value(json!({
        "name": " invalid name",
        "initial_message": " ",
        "workspace_id": "workspace-a",
        "sandbox_id": "sandbox-a",
        "repository": {
            "url": "https://github.com/owner/project",
            "connection_id": ".invalid"
        }
    }))
    .expect("request fixture");
    let mut request = request;
    let invalid = |request: &AgentLifecycleCreateRequest, expected: &str| {
        assert!(matches!(
            validate_request(request),
            Err(AgentLifecycleProvisioningError::Invalid(ref detail)) if detail == expected
        ));
    };
    invalid(&request, "name must contain 1-80 non-control bytes");
    request.name = "Valid Agent".into();
    invalid(
        &request,
        "initial_message must contain non-whitespace text and at most 262144 UTF-8 bytes",
    );
    request.initial_message = Some("do the work".into());
    invalid(
        &request,
        "repository tasks require a new Sandbox; existing Workspace and Sandbox context cannot be replaced",
    );
    request.workspace_id = None;
    request.sandbox_id = None;
    invalid(&request, "GitHub connection id is invalid");
    let repository = request.repository.as_mut().expect("repository");
    repository.connection_id = Some("valid_connection".into());
    repository.url = "https://github.com/owner/project%20".into();
    repository.reference = Some("bad..ref".into());
    invalid(&request, "repository must be an HTTPS GitHub URL");
    request.repository.as_mut().expect("repository").url =
        "https://github.com/owner/project".into();
    invalid(&request, "repository ref is invalid");
    request.repository.as_mut().expect("repository").reference = Some("valid/ref".into());
    validate_request(&request).expect("the original valid request is admitted");
}

#[test]
fn connection_refusal_uses_the_original_target_and_each_service() {
    let target = json!({"type":"workspace", "id":"ws-original"});
    let services = vec![
        ServiceId::new("first"),
        ServiceId::new("second"),
        ServiceId::new("first"),
    ];
    let required = connection_error(
        SandboxCredentialPrerequisiteError::ConnectionsRequired { services },
        target.clone(),
    );
    assert!(matches!(
        required,
        AgentLifecycleProvisioningError::ConnectionRequired { services, connection_target }
            if services == ["first", "second", "first"] && connection_target == target
    ));
    let setup = connection_error(
        SandboxCredentialPrerequisiteError::SetupRequired,
        target.clone(),
    );
    assert!(matches!(
        setup,
        AgentLifecycleProvisioningError::ConnectionRequired { services, connection_target }
            if services == ["cma-credentials"] && connection_target == target
    ));
    let unavailable = connection_error(
        SandboxCredentialPrerequisiteError::Unavailable("internal".into()),
        target,
    );
    assert!(matches!(
        unavailable,
        AgentLifecycleProvisioningError::Unavailable
    ));
}
