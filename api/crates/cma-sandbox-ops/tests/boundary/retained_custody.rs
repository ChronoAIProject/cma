use cma_sandbox_ops::rules::{
    retained_credential_validation_needed, retained_request_route, RetainedBindingSource,
    RetainedRequestRoute,
};
use cma_sandbox_ops::runtime_attachment::retained_runtime_request;
use layer2_core::sandbox::{SandboxServiceGrant, SandboxServiceScopeRevision};
use layer2_core::ServiceId;
use layer3_adapter::AdapterError;

#[test]
fn retained_credential_validation_rule() {
    use RetainedBindingSource::{Current, Refused, Suspended};

    assert!(retained_credential_validation_needed(Suspended, Some(7)));
    assert!(!retained_credential_validation_needed(Suspended, Some(0)));
    assert!(!retained_credential_validation_needed(Suspended, None));
    assert!(!retained_credential_validation_needed(Current, Some(7)));
    assert!(!retained_credential_validation_needed(Refused, Some(7)));
}

#[test]
fn retained_request_route_rule() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let binding = sandbox.runtime.clone().unwrap();
    let scope_absent = |error| matches!(error, AdapterError::Rejected(detail) if detail == "suspended runtime credential scope is absent");
    sandbox.credential.key_generation = 7;
    sandbox.credential.current.as_mut().unwrap().generation = 7;
    sandbox.credential.reaches = vec![ServiceId("original".into())];
    sandbox.credential.service_grants = [(6, "earlier"), (7, "at-cutoff"), (8, "later")]
        .into_iter()
        .map(|(floor, service)| SandboxServiceGrant {
            services: vec![ServiceId(service.into())],
            authorized_by: sandbox.owner.clone(),
            authorized_at: sandbox.updated_at.clone(),
            credential_generation_floor: floor,
        })
        .collect();
    assert!(sandbox.credential.validate());

    sandbox.credential.delivered = false;
    assert!(!sandbox.credential.validate());
    let rendered = retained_runtime_request(&sandbox, &binding, "fixture").unwrap();
    assert_eq!(
        rendered.spec.reaches,
        ["at-cutoff", "earlier", "later", "original"]
    );

    // The same binding in both slots still uses the suspended authority.
    sandbox.lifecycle.suspended_runtime = Some(Box::new(binding.clone()));
    assert!(scope_absent(
        retained_runtime_request(&sandbox, &binding, "fixture").unwrap_err()
    ));
    sandbox.runtime = None;
    assert!(scope_absent(
        retained_runtime_request(&sandbox, &binding, "fixture").unwrap_err()
    ));
    assert_eq!(
        retained_request_route(
            RetainedBindingSource::Suspended,
            Some(7),
            Some(false),
            false
        ),
        RetainedRequestRoute::InvalidCredential
    );

    sandbox.credential.delivered = true;
    let accepted = retained_runtime_request(&sandbox, &binding, "fixture").unwrap();
    assert_eq!(accepted.spec.reaches, ["earlier", "original"]);
    assert_eq!(accepted.generation, 1);

    let current = sandbox.credential.current.take().unwrap();
    sandbox.credential.delivered = false;
    assert!(scope_absent(
        retained_runtime_request(&sandbox, &binding, "fixture").unwrap_err()
    ));
    sandbox.credential.delivered = true;
    sandbox.credential.current = Some(current);
    sandbox.credential.current.as_mut().unwrap().generation = 0;
    assert!(scope_absent(
        retained_runtime_request(&sandbox, &binding, "fixture").unwrap_err()
    ));
    sandbox.credential.current.as_mut().unwrap().generation = 7;

    let mut foreign = binding;
    foreign.bound_at = "other-bound-time".into();
    assert!(matches!(
        retained_runtime_request(&sandbox, &foreign, "fixture"),
        Err(AdapterError::Rejected(detail)) if detail == "retained runtime binding is not current or suspended"
    ));
}

#[test]
fn retained_scope_reaches_rule() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let binding = sandbox.runtime.take().unwrap();
    sandbox.lifecycle.suspended_runtime = Some(Box::new(binding.clone()));

    let mut recorded = binding.clone();
    recorded.boot_id = Some("different-boot".into());
    recorded.bound_at = "different-bound-time".into();
    sandbox.credential.service_scope = Some(SandboxServiceScopeRevision {
        revision: 1,
        services: vec![ServiceId("approved".into())],
        connection: None,
        authorized_by: sandbox.owner.clone(),
        authorized_at: sandbox.updated_at.clone(),
        credential_generation_floor: 1,
        runtime: recorded.clone(),
        runtime_services: vec![ServiceId("original-startup".into())],
    });
    assert_eq!(
        retained_runtime_request(&sandbox, &binding, "fixture")
            .unwrap()
            .spec
            .reaches,
        ["original-startup"]
    );
    for other_runtime in [
        layer2_core::sandbox::RuntimeBinding {
            runtime_id: "foreign-handle".into(),
            ..recorded.clone()
        },
        layer2_core::sandbox::RuntimeBinding {
            runtime_version: "foreign-image".into(),
            ..recorded.clone()
        },
        layer2_core::sandbox::RuntimeBinding {
            provision_generation: Some(2),
            ..recorded
        },
    ] {
        sandbox.credential.service_scope.as_mut().unwrap().runtime = other_runtime;
        assert_eq!(
            retained_runtime_request(&sandbox, &binding, "fixture")
                .unwrap()
                .spec
                .reaches,
            ["approved"]
        );
    }
}
