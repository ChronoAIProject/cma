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
    assert_eq!(rendered.expected_image.as_deref(), Some(binding.runtime_version.as_str()));
    assert_eq!(rendered.handle, layer3_adapter::RuntimeHandle::new(&binding.runtime_id));
    let mut missing_generation = binding.clone();
    for generation in [None, Some(0)] {
        missing_generation.provision_generation = generation;
        assert!(matches!(
            retained_runtime_request(&sandbox, &missing_generation, "fixture"),
            Err(AdapterError::Rejected(detail)) if detail == "retained runtime generation is absent"
        ));
    }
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

#[test]
fn runtime_recovery_preserves_original_request_and_refusals() {
    use cma_sandbox_ops::runtime_attachment::{
        recovery_runtime_request, reserved_recovery_runtime_request,
    };
    use layer2_core::sandbox::{
        SandboxRotationIdentity, SandboxUnpublishedRecoveryProof,
        SandboxUnpublishedRecoverySnapshot, SandboxUnpublishedRecoveryState,
    };

    let (mut sandbox, _) = super::runtime_authority_fixture();
    let binding = sandbox.runtime.clone().unwrap();
    let original = retained_runtime_request(&sandbox, &binding, "fixture").unwrap();
    assert_eq!(
        recovery_runtime_request(&sandbox, &binding, "fixture").unwrap(),
        original
    );
    let snapshot = SandboxUnpublishedRecoverySnapshot {
        sandbox: sandbox.clone(),
        agents: Vec::new(),
        workspaces: Vec::new(),
    };
    assert!(matches!(
        reserved_recovery_runtime_request(&snapshot, "fixture"),
        Err(AdapterError::Rejected(detail)) if detail == "failed recovery reservation changed"
    ));

    sandbox.lifecycle.unpublished_recovery = Some(Box::new(SandboxUnpublishedRecoveryState {
        operation_id: "operation".into(),
        admitted_at: sandbox.updated_at.clone(),
        identity: SandboxRotationIdentity {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            profile_id: sandbox.profile.id.clone(),
            profile_revision: sandbox.profile.revision,
            profile_digest: sandbox.profile.digest.clone(),
            agents: Vec::new(),
        },
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: sandbox.id.clone(),
            runtime_id: binding.runtime_id.clone(),
            runtime_generation: binding.provision_generation.unwrap(),
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: "home".into(),
            boot_id: binding.boot_id.clone(),
            runtime_process_absent: true,
            requires_native_quiescence: false,
            provider_plan: serde_json::json!({}),
            provider_plan_sha256: String::new(),
            conversations: Vec::new(),
        }),
        quiescence: None,
    }));
    assert!(matches!(
        recovery_runtime_request(&sandbox, &binding, "fixture"),
        Err(AdapterError::Rejected(detail)) if detail == "admitted recovery allocation changed"
    ));
    let unknown_generation = layer2_core::sandbox::RuntimeBinding {
        provision_generation: None,
        ..binding
    };
    assert!(matches!(
        recovery_runtime_request(&sandbox, &unknown_generation, "fixture"),
        Err(AdapterError::Rejected(detail)) if detail == "retained runtime generation is absent"
    ));

    let snapshot = stalled_runtime_for_request();
    let binding = snapshot.sandbox.unpublished_recovery_binding().unwrap();
    let original = retained_runtime_request(&snapshot.sandbox, binding, "fixture").unwrap();
    assert_eq!(original.generation, 1);
    let mut expected = original.clone();
    expected.generation = 2;
    assert_eq!(
        reserved_recovery_runtime_request(&snapshot, "fixture").unwrap(),
        Some(expected.clone())
    );
    assert_eq!(binding.provision_generation, Some(1));

    let mut changed = snapshot.clone();
    let credit = changed
        .sandbox
        .credential
        .current
        .as_ref()
        .unwrap()
        .generation;
    changed
        .sandbox
        .credential
        .service_grants
        .push(SandboxServiceGrant {
            services: vec![ServiceId("new-reach".into())],
            authorized_by: changed.sandbox.owner.clone(),
            authorized_at: changed.sandbox.updated_at.clone(),
            credential_generation_floor: credit,
        });
    let changed_binding = changed.sandbox.unpublished_recovery_binding().unwrap();
    assert!(changed.recovery_provision_reservation().unwrap().is_some());
    let still_retained =
        retained_runtime_request(&changed.sandbox, changed_binding, "fixture").unwrap();
    let rendered =
        cma_sandbox_ops::runtime_mapping::sandbox_spec(&changed.sandbox, "fixture").unwrap();
    assert_eq!(still_retained.spec, original.spec);
    assert_eq!(rendered.reaches, ["new-reach"]);
    assert!(matches!(
        reserved_recovery_runtime_request(&changed, "fixture"),
        Err(AdapterError::Rejected(detail)) if detail == "failed recovery reservation changed"
    ));

    let reservation = snapshot.recovery_provision_reservation().unwrap().unwrap();
    let provider_plan = serde_json::json!({"inspection": "retained-fixture"});
    let lease = snapshot.sandbox.in_flight_operation().unwrap();
    let requested = layer2_core::sandbox::SandboxUnpublishedRecoveryRequest {
        snapshot: snapshot.clone(),
        proof: SandboxUnpublishedRecoveryProof {
            sandbox_id: snapshot.sandbox.id.clone(),
            runtime_id: binding.runtime_id.clone(),
            runtime_generation: 1,
            reserved_provision: Some(reservation.clone()),
            observed_provision_generation: None,
            home_identity: snapshot.home_identity().unwrap(),
            boot_id: None,
            runtime_process_absent: true,
            requires_native_quiescence: true,
            provider_plan_sha256: SandboxUnpublishedRecoveryProof::provider_plan_digest(
                &provider_plan,
            )
            .unwrap(),
            provider_plan,
            conversations: Vec::new(),
        },
        target_runtime_version: binding.runtime_version.clone(),
        released_runtime: None,
        automatic: false,
        requested_at: snapshot.sandbox.updated_at.clone(),
    };
    let admission_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(&snapshot.sandbox.updated_at).unwrap())
            .unwrap()
            * 1000;
    let successor = layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
        Some(lease),
        "recovery".into(),
        layer2_core::sandbox::lifecycle::MajorOpKind::UpdateSandboxImage,
        lease.owner_member.clone(),
        admission_ms,
    )
    .unwrap();
    let admitted =
        layer2_core::sandbox::apply_unpublished_runtime_recovery(&snapshot, &requested, successor)
            .unwrap()
            .sandbox;
    assert_eq!(
        recovery_runtime_request(&admitted, binding, "fixture").unwrap(),
        expected
    );
    assert_eq!(
        admitted.lifecycle.suspended_runtime.as_deref(),
        Some(binding)
    );

    let mut current_only = admitted;
    let mut other_binding = binding.clone();
    other_binding.bound_at = "2026-09-05T01:00:00Z".into();
    current_only.runtime = Some(other_binding.clone());
    let state = current_only
        .lifecycle
        .unpublished_recovery
        .as_mut()
        .unwrap();
    state.quiescence = Some(layer2_core::sandbox::SandboxUnpublishedRecoveryQuiescence {
        operation_id: state.operation_id.clone(),
        runtime_id: state.proof.runtime_id.clone(),
        runtime_generation: state.proof.runtime_generation,
        home_identity: state.proof.home_identity.clone(),
        boot_id: state.proof.boot_id.clone(),
        provider_plan_sha256: state.proof.provider_plan_sha256.clone(),
        runtime_process_absent: true,
        conversations: Vec::new(),
        completed_at: state.admitted_at.clone(),
    });
    current_only
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .unwrap()
        .validate_for(&current_only)
        .unwrap();
    assert!(retained_runtime_request(&current_only, &other_binding, "fixture").is_ok());
    assert!(matches!(
        recovery_runtime_request(&current_only, &other_binding, "fixture"),
        Err(AdapterError::Rejected(detail)) if detail == "recovery allocation has no exact retained source"
    ));
}

fn stalled_runtime_for_request() -> layer2_core::sandbox::SandboxUnpublishedRecoverySnapshot {
    use layer2_core::sandbox::{
        store::{
            apply_sandbox_runtime_loss, SandboxRuntimeLossApplication, SandboxRuntimeLossRequest,
        },
        SandboxUnpublishedRecoverySnapshot,
    };

    let (mut active, _) = super::runtime_authority_fixture();
    active.lifecycle.home = Some(Box::new(native_recovery_home(&active)));
    active.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:member:sandbox-uid".into();
    active.validate().unwrap();
    let request = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: active.runtime.clone(),
        expected_lease: None,
        retain_runtime: true,
        native_retirement_finality: false,
        interruption_cause: Default::default(),
        observed_at: active.updated_at.clone(),
    };
    let SandboxRuntimeLossApplication::Persist(mutation) =
        apply_sandbox_runtime_loss(&active, &[], &request).unwrap()
    else {
        panic!("the exact retained runtime loss should schedule revival");
    };
    let mut sandbox = mutation.sandbox;
    let lease = sandbox.in_flight_operation().unwrap().clone();
    let at = sandbox.updated_at.clone();
    let generation = sandbox.lifecycle.runtime_generation_high_water;
    assert_eq!(generation, 2);
    sandbox.lifecycle.runtime_provision =
        Some(layer2_core::sandbox::SandboxRuntimeProvisionReservation {
            operation_id: lease.op_id.clone(),
            generation,
        });
    sandbox
        .retry_lifecycle(at.clone(), &lease.owner_member, lease.op_fence, at)
        .unwrap();
    let snapshot = SandboxUnpublishedRecoverySnapshot {
        sandbox,
        agents: Vec::new(),
        workspaces: Vec::new(),
    };
    snapshot.validate().unwrap();
    snapshot
}

fn native_recovery_home(
    sandbox: &layer2_core::sandbox::Sandbox,
) -> layer2_core::sandbox::SandboxHome {
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
    use layer3_adapter::agent_sandbox::*;
    use layer3_adapter::{
        HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
        RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
    };
    let id = &sandbox.id;
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "standard-rwo".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(id, policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &["recovery-fixture", "default", "runtime"],
        )
        .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.to_string(),
                        ),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: sandbox.profile.content.cpu_millis,
                memory_mib: sandbox.profile.content.memory_mib,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            claim,
            "sandbox-uid".into(),
            "storage-uid".into(),
        ))),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "storage-uid".into(),
    })
    .unwrap();
    home
}
