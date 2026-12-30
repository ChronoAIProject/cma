use super::*;

#[tokio::test]
async fn a_pending_claim_withholds_finality_after_the_controller_send_is_settled() {
    use std::sync::atomic::Ordering::SeqCst;

    use crate::agent_sandbox::{NativePoolBinding, NativePoolClaimRequest};
    use crate::create_allocation::CreateAllocationClaim;

    let provider = Arc::new(Provider::default());
    provider.refuse_post.store(true, SeqCst);
    let transport = provider.clone();
    let service = tower::service_fn(move |request| provider_response(transport.clone(), request));
    let config = crate::agent_sandbox::tests::config();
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
            [crate::provider::ProviderSandboxRequest::NATIVE_ALLOCATION_KEY]
            .clone(),
        originating_fence: 1,
        operation_id: "mixed-create-fixture".into(),
        runtime_generation: provision.generation,
    };
    let spec = crate::agent_sandbox::pool::create_rollback_test_pool_spec();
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
    let desired = crate::agent_sandbox::pool::create_rollback_test_claim(&config, &target).unwrap();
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
        crate::agent_sandbox::pool::create_rollback_test_claim(&config, &changed_claim.request)
            .unwrap();
    assert_eq!(changed_desired.name_any(), desired.name_any());
    assert_ne!(
        allocation_dispatch::request_digest(&changed_desired).unwrap(),
        post.request_digest
    );
    assert!(matches!(
        client
            .finalize_create_allocation(&changed, journal.as_ref())
            .await,
        Err(crate::AdapterError::Rejected(_))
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
        Err(crate::AdapterError::Rejected(_))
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
        Err(crate::AdapterError::Unavailable(message))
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
