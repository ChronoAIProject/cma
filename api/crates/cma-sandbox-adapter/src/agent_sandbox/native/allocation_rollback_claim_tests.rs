#[tokio::test]
async fn a_pending_claim_withholds_finality_after_the_controller_send_is_settled() {
    use std::sync::atomic::Ordering::SeqCst;

    use crate::agent_sandbox::native::{
        NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup, NativePoolMember,
    };
    use crate::create_allocation::CreateAllocationClaim;

    let provider = Arc::new(Provider::default());
    provider.refuse_post.store(true, SeqCst);
    let transport = provider.clone();
    let service = tower::service_fn(move |request| provider_response(transport.clone(), request));
    let config = super::super::tests::config();
    let client = AgentSandboxClient::new(
        kube::Client::new(service, "cma-test"),
        config.clone(),
        "fixture",
    )
    .unwrap();
    let provision = model::direct_native_provision_request();
    let request = crate::hosted::HostedDeployment::default()
        .render_request(&provision)
        .unwrap();
    let allocation = CreateAllocation {
        sandbox_id: request.metadata["cma/sandbox"].clone(),
        allocation_id: request.metadata
            [crate::provider_model::ProviderSandboxRequest::NATIVE_ALLOCATION_KEY]
            .clone(),
        originating_fence: 1,
        operation_id: "mixed-create-fixture".into(),
        runtime_generation: provision.generation,
    };
    let spec = super::super::pool::create_rollback_test_pool_spec();
    let plan = client.warm_pools().plan(&spec).unwrap();
    let prefix = &plan.config_sha256[..48];
    let target = NativePoolClaimRequest {
        home: crate::HomeVolumeRequest {
            scope: Some(client.legacy_home_scope.clone()),
            volume_id: "fixture-home".into(),
            sandbox_id: allocation.sandbox_id.clone(),
            policy: spec.home.clone(),
        },
        pool: NativePoolBinding {
            spec,
            pod_policy: plan.pod_policy,
            name: format!("cma-pool-{prefix}"),
            uid: "fixture-pool-uid".into(),
            template_name: format!("cma-template-{prefix}"),
            template_uid: "fixture-template-uid".into(),
            config_sha256: plan.config_sha256,
        },
        runtime_generation: provision.generation,
    };
    let desired = super::super::pool::create_rollback_test_claim(&config, &target).unwrap();
    let post = AllocationPost {
        allocation: allocation.clone(),
        scope: client.scope.clone(),
        namespace: config.namespace.clone(),
        resource: AllocationResource::Claim,
        name: desired.name_any(),
        request_digest: allocation_dispatch::request_digest(&desired).unwrap(),
    };
    let journal = Arc::new(Journal::default());
    assert!(
        with_allocation_dispatch(allocation.clone(), journal.clone(), client.create(&request))
            .await
            .is_err()
    );
    assert_eq!(
        journal.begin_post(&post).await.unwrap(),
        AllocationSend::Send
    );
    journal.closed.store(true, SeqCst);
    assert_eq!(
        journal.begin_post(&post).await.unwrap(),
        AllocationSend::Closed
    );
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: "successor".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "fence-fixture".into(),
        original_runtime: None,
        native_claim: Some(Box::new(CreateAllocationClaim {
            request: target,
            recorded: None,
        })),
    };
    assert!(client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .is_none());

    let mut changed = rollback.clone();
    let changed_claim = changed.native_claim.as_mut().unwrap();
    changed_claim.request.home.volume_id = "another-fixture-home".into();
    let changed_desired =
        super::super::pool::create_rollback_test_claim(&config, &changed_claim.request).unwrap();
    assert_eq!(changed_desired.name_any(), desired.name_any());
    assert_ne!(
        allocation_dispatch::request_digest(&changed_desired).unwrap(),
        post.request_digest
    );
    assert!(matches!(
        client
            .finalize_create_allocation(&changed, journal.as_ref())
            .await,
        Err(cma_sandbox_contract::error::AdapterError::Rejected(_))
    ));

    let known_uid = Journal {
        closed: true.into(),
        record: Mutex::new(journal.record.lock().unwrap().clone()),
        claim: Mutex::new(journal.claim.lock().unwrap().clone()),
        ..Journal::default()
    };
    known_uid
        .observe_post(
            &post,
            &AllocationObject {
                uid: "original-claim".into(),
                resource_version: "7".into(),
            },
        )
        .await
        .unwrap();
    assert!(known_uid
        .claim
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .claim_cleanup
        .is_none());
    assert!(matches!(
        client
            .finalize_create_allocation(&changed, &known_uid)
            .await,
        Err(cma_sandbox_contract::error::AdapterError::Rejected(_))
    ));

    journal.refuse_post(&post).await.unwrap();
    // The Claim refusal can coexist with a lost direct Sandbox response. Only the
    // direct journal can settle that send, even when both named GETs return 404.
    let unresolved_direct = Journal {
        closed: true.into(),
        record: Mutex::new(journal.record.lock().unwrap().clone()),
        claim: Mutex::new(journal.claim.lock().unwrap().clone()),
        ..Journal::default()
    };
    unresolved_direct
        .record
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .refused = false;
    assert!(client
        .finalize_create_allocation(&rollback, &unresolved_direct)
        .await
        .unwrap()
        .is_none());

    // Isolate the refused Claim from the direct controller's inventory reads.
    let claim_only = Journal {
        closed: true.into(),
        record: Mutex::default(),
        claim: Mutex::new(journal.claim.lock().unwrap().clone()),
        ..Journal::default()
    };
    *provider.claim_named_pod.lock().unwrap() = Some(post.name.clone());
    assert!(client
        .finalize_create_allocation(&rollback, &claim_only)
        .await
        .unwrap()
        .is_none());

    provider.fail_pod_inventory.store(true, SeqCst);
    assert!(matches!(
        client.finalize_create_allocation(&rollback, &claim_only).await,
        Err(cma_sandbox_contract::error::AdapterError::Unavailable(message))
            if message == "Kubernetes Sandbox operation failed"
    ));
    provider.fail_pod_inventory.store(false, SeqCst);
    *provider.claim_named_pod.lock().unwrap() = None;

    let proof = client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .unwrap();
    assert!(proof.matches(&rollback));
    assert!(proof.controller().is_none());
    assert!(proof.claim().is_none());
    assert_eq!(proof.claim_list_version(), Some("absent-get"));
    assert_eq!(
        proof.claim_compute_inventory(),
        Some(("absent-get", "absent-get"))
    );

    let direct_name = journal
        .record
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .post
        .name
        .clone();
    let mut direct_runtime = rollback.clone();
    direct_runtime.original_runtime =
        Some(cma_runtime_wire::runtime::RuntimeHandle(format!("agent-sandbox:{direct_name}:direct-uid")));
    assert!(matches!(
        client.finalize_create_allocation(&direct_runtime, journal.as_ref()).await,
        Err(cma_sandbox_contract::error::AdapterError::Rejected(message))
            if message == "refused Create has an allocation identity"
    ));
    let mut native_runtime = rollback.clone();
    assert_ne!(direct_name, "native-member");
    native_runtime.original_runtime =
        Some(cma_runtime_wire::runtime::RuntimeHandle("agent-sandbox:native-member:native-uid".into()));
    assert!(matches!(
        client.finalize_create_allocation(&native_runtime, journal.as_ref()).await,
        Err(cma_sandbox_contract::error::AdapterError::Rejected(message))
            if message == "refused Create has a native Claim identity"
    ));

    let controller = AllocationObject {
        uid: "direct-controller-uid".into(),
        resource_version: "direct-controller-version".into(),
    };
    let claim = AllocationObject {
        uid: "native-claim-uid".into(),
        resource_version: "native-claim-version".into(),
    };
    let request = rollback.native_claim.as_ref().unwrap().request.clone();
    let cleanup = NativePoolCleanup {
        claim: Some(NativePoolClaim {
            request: request.clone(),
            name: post.name.clone(),
            uid: claim.uid.clone(),
            resource_version: claim.resource_version.clone(),
            sandbox_name: Some("native-member".into()),
        }),
        request,
        members: vec![NativePoolMember {
            name: "native-member".into(),
            uid: "native-uid".into(),
            pvc_uid: Some("native-volume-uid".into()),
        }],
    };
    let direct = CreateAllocationFinality {
        rollback: rollback.clone(),
        controller: Some(controller.clone()),
        claim: None,
        claim_list_version: None,
        claim_compute_inventory: None,
        claim_cleanup: None,
        controller_list_version: "direct-controllers".into(),
        pod_list_version: "direct-pods".into(),
    };
    let native = CreateAllocationFinality {
        rollback: rollback.clone(),
        controller: None,
        claim: Some(claim.clone()),
        claim_list_version: Some("native-claims".into()),
        claim_compute_inventory: None,
        claim_cleanup: Some(cleanup.clone()),
        controller_list_version: "native-controllers".into(),
        pod_list_version: "native-pods".into(),
    };
    let mixed = merge_rollback_finality(direct, native);
    assert!(mixed.matches(&rollback));
    assert_eq!(mixed.controller(), Some(&controller));
    assert_eq!(mixed.claim(), Some(&claim));
    assert_eq!(mixed.claim_list_version(), Some("native-claims"));
    assert_eq!(
        mixed.inventory_versions(),
        ("direct-controllers", "direct-pods"),
    );
    assert_eq!(
        mixed.claim_compute_inventory(),
        Some(("native-controllers", "native-pods")),
    );
    assert_eq!(mixed.claim_cleanup(), Some(&cleanup));

    let calls = provider.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|method| **method == Method::POST)
            .count(),
        1
    );
    assert!(!calls.contains(&Method::DELETE));
}
