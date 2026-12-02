use super::warmup_tests::{bind_warm_home, warm_runtime_spec};
use super::*;
use crate::sandbox::warmup::prepare_environment;
use layer2_core::sandbox::{ProvisioningExecution, WarmSandbox, WarmSandboxPlan, WarmSandboxState};

async fn provision(harness: &Harness, candidate: &Sandbox) -> (CodexAdapter, WarmSandbox) {
    let mut reaches = candidate.credential.reaches.clone();
    reaches.sort();
    let mut record = WarmSandbox::new(
        WarmSandboxPlan {
            profile: candidate.profile.clone(),
            workspaces: Vec::new(),
            reaches,
            runtime_version: runtime_image(),
            execution: ProvisioningExecution::default(),
        },
        layer2_core::now_rfc3339(),
    )
    .unwrap();
    let homes = bind_warm_home(&mut record);
    let adapter = CodexAdapter::with_backend(harness.backend.clone(), warm_runtime_spec(&record))
        .with_home_volumes(homes);
    let installing = prepare_environment(&adapter, "test", &record, None)
        .await
        .unwrap();
    assert_eq!(installing.state, WarmSandboxState::Bootstrapping);
    assert!(installing.runtime.as_ref().unwrap().valid_boot_id());
    (adapter, installing)
}

async fn prepare(harness: &Harness, candidate: &Sandbox) -> WarmSandbox {
    let (adapter, installing) = provision(harness, candidate).await;
    let ready = prepare_environment(&adapter, "test", &installing, None)
        .await
        .unwrap();
    ready.validate().unwrap();
    assert_eq!(ready.state, WarmSandboxState::Ready);
    ready
}

#[tokio::test]
async fn warm_install_precedes_credentials_and_admission_reuses_exact_runtime() {
    let harness = Harness::new(vec!["install test-tool".into()], 0, Duration::from_secs(60)).await;
    harness.backend.record_credential_requests();
    let mut candidate = harness.create().await;
    candidate.name.push_str("-warm");
    let mut ready = prepare(&harness, &candidate).await;
    let id = ready.id.clone();
    let owner = candidate.owner.clone();
    let prepared_runtime = ready.runtime.clone().expect("prepared runtime");
    let handle = RuntimeHandle::new(&prepared_runtime.runtime_id);
    let installed_digest = ready
        .installed_request_sha256
        .clone()
        .expect("prepared installation proof");
    let bootstraps_before_claim = harness.backend.bootstrap_requests().len();
    assert!(
        !harness
            .backend
            .snapshot(&handle)
            .await
            .unwrap()
            .credential_delivered
    );
    assert!(harness.actions.snapshot().is_empty());
    ready
        .claim(
            &mut candidate,
            &runtime_image(),
            &layer2_core::now_rfc3339(),
        )
        .unwrap();
    assert_eq!(
        ready.installed_request_sha256.as_ref(),
        Some(&installed_digest)
    );
    assert_eq!(candidate.lifecycle.home, ready.home);
    assert!(candidate.work.prepared_installation_digest.is_none());
    harness.store.create_sandbox(candidate).await.unwrap();
    let active = harness
        .drive_active(&id, SystemTime::now() + Duration::from_secs(1))
        .await;
    assert_eq!(active.id, id);
    assert_eq!(active.owner, owner);
    let runtime = active.runtime.as_ref().expect("transferred runtime");
    assert_eq!(runtime.runtime_id, prepared_runtime.runtime_id);
    assert_eq!(runtime.runtime_version, prepared_runtime.runtime_version);
    assert_eq!(
        runtime.provision_generation,
        prepared_runtime.provision_generation
    );
    assert_eq!(harness.adapter.runtime_inventory().await.unwrap().len(), 1);
    assert!(
        harness
            .backend
            .snapshot(&handle)
            .await
            .unwrap()
            .credential_delivered
    );
    assert_eq!(
        harness.backend.bootstrap_requests().len(),
        bootstraps_before_claim,
        "prepared adoption retains the original installation without another bootstrap"
    );
    assert!(active.work.prepared_installation_digest.is_none());
}

#[tokio::test]
async fn lost_warm_runtime_is_replaced_before_any_user_credential_is_delivered() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    harness.backend.record_credential_requests();
    let mut candidate = harness.create().await;
    candidate.name.push_str("-warm");
    let mut ready = prepare(&harness, &candidate).await;
    let bootstraps_before_claim = harness.backend.bootstrap_requests().len();
    let id = ready.id.clone();
    ready
        .claim(
            &mut candidate,
            &runtime_image(),
            &layer2_core::now_rfc3339(),
        )
        .unwrap();
    assert_eq!(candidate.lifecycle.home, ready.home);
    harness.store.create_sandbox(candidate).await.unwrap();
    let old = harness
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .pop()
        .unwrap();
    harness.adapter.reclaim_runtime(&old).await.unwrap();
    crate::sandbox::reconciliation::SandboxReconciler::new(
        harness.store.clone(),
        harness.adapter.clone(),
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(SystemTime::now())
    .await
    .unwrap();
    assert_eq!(
        harness.stored(&id).await.status,
        SandboxStatus::Provisioning
    );
    let active = harness
        .drive_active(&id, SystemTime::now() + Duration::from_secs(1))
        .await;
    assert_eq!(active.id, id);
    let binding = active.runtime.as_ref().unwrap();
    assert_ne!(binding.runtime_id, old.handle.as_str());
    assert_eq!(
        binding.runtime_version,
        ready.runtime.as_ref().unwrap().runtime_version
    );
    assert_eq!(binding.provision_generation, Some(2));
    assert_eq!(harness.adapter.runtime_inventory().await.unwrap().len(), 1);
    let bootstraps = harness.backend.bootstrap_requests();
    let [(handle, request)] = &bootstraps[bootstraps_before_claim..] else {
        panic!("expected one bootstrap for the replacement runtime");
    };
    assert_eq!(handle.as_str(), binding.runtime_id);
    let provenance = request.provenance.as_ref().expect("bootstrap provenance");
    assert_eq!(provenance.runtime.sandbox_id, id.as_str());
    assert_eq!(provenance.runtime.generation, 2);
    assert_eq!(
        request.request.install.commands,
        ready.plan.profile.content.software_install_commands
    );
    assert!(active.work.prepared_installation_digest.is_none());
    assert!(
        harness
            .backend
            .snapshot(&RuntimeHandle::new(&binding.runtime_id))
            .await
            .unwrap()
            .credential_delivered
    );
}

#[tokio::test]
async fn installation_failure_never_becomes_ready_or_obtains_a_user_key() {
    let harness = Harness::new(vec!["install test-tool".into()], 0, Duration::from_secs(60)).await;
    let candidate = harness.create().await;
    let mut reaches = candidate.credential.reaches.clone();
    reaches.sort();
    let record = WarmSandbox::new(
        WarmSandboxPlan {
            workspaces: Vec::new(),
            profile: candidate.profile.clone(),
            reaches,
            runtime_version: runtime_image(),
            execution: ProvisioningExecution::default(),
        },
        layer2_core::now_rfc3339(),
    )
    .unwrap();
    let installing = prepare_environment(harness.adapter.as_ref(), "test", &record, None)
        .await
        .unwrap();
    harness.backend.corrupt_next_install_receipt();
    assert!(
        prepare_environment(harness.adapter.as_ref(), "test", &installing, None)
            .await
            .is_err()
    );
    assert!(harness.actions.snapshot().is_empty());
    let handle = RuntimeHandle::new(&installing.runtime.as_ref().unwrap().runtime_id);
    assert!(
        !harness
            .backend
            .snapshot(&handle)
            .await
            .unwrap()
            .credential_delivered
    );
}

#[tokio::test]
async fn changed_identity_or_incomplete_install_cannot_be_claimed() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let candidate = harness.create().await;
    let ready = prepare(&harness, &candidate).await;
    for variant in 0..4 {
        let mut changed = candidate.clone();
        let mut reservation = ready.clone();
        let mut image = runtime_image();
        match variant {
            0 => changed.profile.id = SandboxProfileId::generate(),
            1 => changed
                .credential
                .reaches
                .push(ServiceId::new("additional-service")),
            2 => image.push_str("-changed"),
            _ => reservation.state = WarmSandboxState::Bootstrapping,
        }
        let before = changed.clone();
        assert!(reservation
            .claim(&mut changed, &image, &layer2_core::now_rfc3339())
            .is_err());
        assert_eq!(changed, before);
    }
    let mut unchanged = candidate;
    let mut reservation = ready;
    reservation
        .claim(
            &mut unchanged,
            &runtime_image(),
            &layer2_core::now_rfc3339(),
        )
        .unwrap();
    assert_eq!(reservation.state, WarmSandboxState::Claimed);
}
