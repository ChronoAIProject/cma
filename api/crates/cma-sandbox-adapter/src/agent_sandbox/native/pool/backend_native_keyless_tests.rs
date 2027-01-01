//! The journaled cold Create admits native pool members with the keyless request that
//! adoption re-renders, and the allocation key is validated before it is dropped.
use super::*;

/// The routed adapter over a status-answering transport for one claimed member.
pub(super) fn status_stack(
    fixture: &Fixture,
    home: &HomeVolumeAttachment,
    authority: &str,
) -> (
    CodexAdapter,
    Arc<AgentSandboxBackend>,
    Arc<StatusTransport>,
    SandboxSpec,
) {
    let transport = Arc::new(StatusTransport {
        state: fixture.state.clone(),
        client: client(fixture, false),
        calls: AtomicUsize::new(0),
        replace_volume: AtomicBool::new(false),
        after_status: Mutex::new(None),
        native_digests: Mutex::new(vec![]),
    });
    let backend = Arc::new(AgentSandboxBackend::new(
        client(fixture, false),
        transport.clone(),
    ));
    let config = super::super::super::super::tests::spec();
    let adapter = CodexAdapter::new(
        backend.clone(),
        CodexSandboxSpec {
            deployment: HostedDeployment {
                image: config.image.clone(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .with_home_volumes(Arc::new(
        crate::RoutedHomeVolumes::new(
            None,
            Some((
                Arc::new(
                    NativeHomeVolumes::new(
                        fixture.kubernetes.clone(),
                        fixture.client.config.clone(),
                        authority,
                    )
                    .unwrap(),
                ),
                home.request.policy.clone(),
            )),
        )
        .unwrap(),
    ));
    let spec = SandboxSpec {
        sandbox_id: home.request.sandbox_id.clone(),
        runtime_image: Some(config.image.uri),
        created_by: Some("cma-test".into()),
        home_volume: Some(Box::new(home.clone())),
        capacity: SandboxCapacity {
            cpu_millis: config.cpu_millis,
            memory_mib: config.memory_mib,
        },
        ..Default::default()
    };
    (adapter, backend, transport, spec)
}

#[test]
fn native_pool_request_drops_a_valid_allocation_key_and_refuses_a_foreign_one() {
    use crate::agent_sandbox::native::pool_runtime::{native_member_request, native_pool_request};
    use crate::provider_model::ProviderSandboxRequest;
    use std::borrow::Cow;

    let key = ProviderSandboxRequest::NATIVE_ALLOCATION_KEY;
    let deployment = HostedDeployment::default();
    let mut provision = crate::agent_sandbox::native::model::direct_native_provision_request();
    let keyed = deployment.render_request(&provision).unwrap();
    provision.native_allocation_key = None;
    let keyless = deployment.render_request(&provision).unwrap();
    assert_eq!(keyed.metadata[key], "sbx-sbx_fixture");
    assert!(!keyless.metadata.contains_key(key));
    let digest =
        |request: &ProviderSandboxRequest| crate::provider_request_digest(request).unwrap();
    assert_ne!(digest(&keyed), digest(&keyless));

    let stripped = native_pool_request(keyed.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&stripped).unwrap(),
        serde_json::to_value(&keyless).unwrap()
    );
    assert_eq!(digest(&stripped), digest(&keyless));
    assert!(matches!(
        native_member_request(&keyless).unwrap(),
        Cow::Borrowed(_)
    ));
    let normalized = native_member_request(&keyed).unwrap();
    assert!(matches!(normalized, Cow::Owned(_)));
    assert_eq!(digest(&normalized), digest(&keyless));

    let mut foreign = keyed;
    foreign.metadata.insert(key.into(), "sbx-sbx_other".into());
    assert!(matches!(
        native_member_request(&foreign),
        Err(AdapterError::Rejected(reason))
            if reason == "native allocation key belongs to another Sandbox"
    ));
}

#[tokio::test]
async fn journaled_cold_create_first_patch_stamps_the_keyless_digest_adoption_proves() {
    use crate::agent_sandbox::native::allocation_rollback::tests::Journal;
    use crate::create_allocation::{with_allocation_dispatch, CreateAllocation};
    use crate::provider_model::ProviderSandboxRequest;

    let key = ProviderSandboxRequest::NATIVE_ALLOCATION_KEY;
    let fresh = unadmitted(HomeVolumeMode::NativeVctEmptyV1).await;
    let (adapter, _, transport, spec) = status_stack(&fresh.fixture, &fresh.home, "fixture");
    start_unadmitted(&fresh.fixture);

    // Production cold Create: the admitted request carries the allocation key and runs
    // inside the journaled dispatch, so the hosted adapter renders the keyed request.
    let allocation = CreateAllocation {
        sandbox_id: "sbx_one".into(),
        allocation_id: "sbx-sbx_one".into(),
        operation_id: "journaled-cold-create".into(),
        originating_fence: 1,
        runtime_generation: 1,
    };
    let provision = crate::RuntimeProvisionRequest::new(1, spec.clone())
        .with_native_allocation_key("sbx-sbx_one".into());
    let handle = with_allocation_dispatch(
        allocation,
        Arc::new(Journal::default()),
        adapter.provision_runtime(&provision),
    )
    .await
    .unwrap();

    let adoption = RuntimeAdoptionRequest::new(1, handle.clone(), spec);
    let keyless = HostedDeployment {
        image: super::super::super::super::tests::spec().image,
        ..Default::default()
    }
    .render_adoption(&adoption, 1)
    .unwrap();
    assert!(!keyless.metadata.contains_key(key));
    let digest = crate::provider_request_digest(&keyless).unwrap();
    let annotations = first_admission_patch(&fresh.fixture);
    assert_eq!(
        annotations[crate::agent_sandbox::native::pool::RUNTIME_REQUEST_ANNOTATION],
        json!(digest)
    );
    let bound_digests = transport.native_digests.lock().unwrap().clone();
    assert!(!bound_digests.is_empty());
    assert!(bound_digests.iter().all(|bound| *bound == digest));

    // The post-create adoption re-renders the runtime without the key and proves it.
    let inspected = adapter
        .inspect_runtime_after(&adoption, &cma_sandbox_contract::inspection_admission::InspectionAdmission::ready())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inspected.observation.handle, handle);
    assert!(inspected.status.unwrap().credential_ready);
}
