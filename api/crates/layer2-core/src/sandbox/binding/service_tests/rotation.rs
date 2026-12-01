use super::*;

#[tokio::test]
async fn binding_preserves_selected_model_route_when_reserving_baseline_services() {
    let f = fixture();
    let mut value = profile("Use selected route");
    let routes = AgentProvider::default().connection_services();
    value["model"]["service"] = json!(routes.legacy_managed);
    let digest = format!("sha256:{}", content_digest(&value).unwrap());
    let binding = f
        .service
        .put(&f.caller, "legacy-route", value, &digest, &f.key)
        .await
        .unwrap();
    f.service.reconcile_binding(&binding).await.unwrap();
    let sandbox = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let services = &sandbox.credential.reaches;
    assert!(services.contains(&ServiceId::new("baseline")));
    assert!(services.contains(&ServiceId::new(routes.legacy_managed)));
    assert!(!services.contains(&ServiceId::new(routes.managed)));
}

#[tokio::test]
async fn rotation_keeps_environment_and_conversation_generation_and_supports_paused_delivery() {
    let f = fixture();
    let binding = f.ready().await;
    let mut sandbox = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let runtime = RuntimeBinding {
        boot_id: None,
        runtime_id: "binding-runtime".into(),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(1),
        bound_at: sandbox.created_at.clone(),
    };
    sandbox.runtime = Some(runtime.clone());
    sandbox.lifecycle.runtime_generation_high_water = 1;
    let new_key =
        ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let next = binding
        .rotate_credential(new_key.sha256(), crate::now_rfc3339())
        .unwrap();
    assert_eq!(next.generation, binding.generation);
    assert_eq!(next.sandbox_id, binding.sandbox_id);
    assert_eq!(next.workspace_id, binding.workspace_id);
    let mut authority = sandbox.credential.current.clone().unwrap();
    authority.generation += 1;
    authority.provider_key_id = format!("provided-{}", new_key.sha256());
    let mut active = next
        .admit_credential_delivery(&sandbox, authority.clone())
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.runtime, sandbox.runtime);
    assert_eq!(active.work, sandbox.work);
    assert_eq!(active.credential.pending.as_ref(), Some(&authority));
    assert_eq!(active.credential.current, sandbox.credential.current);
    assert!(!next.credential_delivery_complete(&active));
    let pending = active.clone();
    let mut wrong_runtime = runtime.clone();
    wrong_runtime.provision_generation = Some(2);
    assert!(active
        .complete_live_credential_delivery(&wrong_runtime, &authority, next.updated_at.clone())
        .is_err());
    let mut wrong_authority = authority.clone();
    wrong_authority.generation += 1;
    assert!(active
        .complete_live_credential_delivery(&runtime, &wrong_authority, next.updated_at.clone())
        .is_err());
    assert_eq!(active, pending);
    let mut forged = active.clone();
    let forged_authority = forged.credential.pending.as_mut().unwrap();
    forged_authority.grant_fingerprint = "f".repeat(64);
    let forged_authority = forged_authority.clone();
    let before = forged.clone();
    assert!(forged
        .complete_live_credential_delivery(&runtime, &forged_authority, next.updated_at.clone())
        .is_err());
    assert_eq!(forged, before);
    active
        .complete_live_credential_delivery(&runtime, &authority, next.updated_at.clone())
        .unwrap();
    assert_eq!(active.credential.current.as_ref(), Some(&authority));
    assert_eq!(active.credential.revoke_debt.len(), 1);
    assert!(!next.credential_delivery_complete(&active));
    let completed = active.clone();
    active
        .complete_live_credential_delivery(&runtime, &authority, next.updated_at.clone())
        .unwrap();
    assert_eq!(active, completed);
    active.credential.revoke_debt.clear();
    assert!(next.credential_delivery_complete(&active));
    let mut paused = sandbox.clone();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.lifecycle.checkpoints.latest = Some(crate::sandbox::lifecycle_test_support::checkpoint(
        1,
        &crate::now_rfc3339(),
    ));
    let rotated = next
        .admit_credential_delivery(&paused, authority.clone())
        .unwrap();
    assert_eq!(rotated.status, SandboxStatus::Paused);
    assert_eq!(rotated.work.step, SandboxWorkStep::None);
    assert_eq!(rotated.credential.current, Some(authority.clone()));
    assert!(next.credential_delivery_complete(&rotated));
    let mut revoking = rotated.clone();
    revoking.credential.queue_revoke(
        sandbox
            .credential
            .current
            .as_ref()
            .unwrap()
            .provider_key_id
            .clone(),
        next.updated_at.clone(),
    );
    assert!(!next.credential_delivery_complete(&revoking));
    let mut stale = rotated.clone();
    stale.credential.key_generation += 1;
    assert!(!next.credential_delivery_complete(&stale));
    let mut undelivered = rotated;
    undelivered.credential.delivered = false;
    assert!(!next.credential_delivery_complete(&undelivered));
    for case in 0..4 {
        let mut invalid = sandbox.clone();
        match case {
            0 => invalid.owner = SubjectId::new("another-owner"),
            1 => invalid.credential.source = SandboxCredentialSource::Managed,
            2 => invalid.credential.pending = Some(authority.clone()),
            _ => invalid
                .work
                .schedule(SandboxWorkStep::Activate, crate::now_rfc3339()),
        }
        assert!(next
            .admit_credential_delivery(&invalid, authority.clone())
            .is_err());
    }
}
