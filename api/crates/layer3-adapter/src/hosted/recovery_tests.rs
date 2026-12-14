use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::{
    AdapterError, RuntimeAdoptionRequest, RuntimeImage, RuntimeProvisionRequest, SandboxAdapter,
    SandboxSpec, RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};

use super::{HostedDeployment, InMemoryHostedBackend};

fn spec() -> SandboxSpec {
    SandboxSpec {
        sandbox_id: "sbx-recovery".into(),
        ..SandboxSpec::default()
    }
}

fn adapter(backend: InMemoryHostedBackend, image: &str) -> CodexAdapter {
    CodexAdapter::with_backend(
        backend,
        CodexSandboxSpec {
            deployment: HostedDeployment {
                image: RuntimeImage {
                    uri: image.into(),
                    labels: [(
                        RUNTIME_CONTRACT_LABEL.into(),
                        RUNTIME_CONTRACT_VERSION.into(),
                    )]
                    .into(),
                },
                ..HostedDeployment::default()
            },
            ..CodexSandboxSpec::default()
        },
    )
}

#[tokio::test]
async fn generations_coexist_and_a_recreated_adapter_adopts_only_the_exact_running_runtime() {
    let backend = InMemoryHostedBackend::default();
    let old = adapter(backend.clone(), "runtime:old");
    let old_handle = old
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec()))
        .await
        .unwrap();
    let replacement = adapter(backend.clone(), "runtime:new");
    let replacement_handle = replacement
        .provision_runtime(&RuntimeProvisionRequest::new(2, spec()))
        .await
        .unwrap();
    assert_ne!(old_handle, replacement_handle);

    let inventory = replacement.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 2);
    assert_eq!(
        inventory
            .iter()
            .map(|runtime| runtime.generation)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_ne!(inventory[0].image_sha256, inventory[1].image_sha256);

    let recreated = adapter(backend, "runtime:new");
    let mismatch = recreated
        .adopt_runtime(&RuntimeAdoptionRequest::new(2, old_handle.clone(), spec()))
        .await
        .unwrap_err();
    assert!(matches!(mismatch, AdapterError::Rejected(_)));
    assert!(matches!(
        recreated.resources(&old_handle).await,
        Err(AdapterError::Unavailable(_))
    ));

    let missing = recreated
        .adopt_runtime(&RuntimeAdoptionRequest::new(
            2,
            crate::RuntimeHandle::new("runtime-absent"),
            spec(),
        ))
        .await
        .unwrap();
    assert!(missing.is_none());

    let adopted = recreated
        .adopt_runtime(&RuntimeAdoptionRequest::new(
            2,
            replacement_handle.clone(),
            spec(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(adopted.handle, replacement_handle);
    assert_eq!(adopted.generation, 2);
    recreated.resources(&replacement_handle).await.unwrap();
}

#[tokio::test]
async fn reclamation_deletes_only_the_exact_observed_runtime_and_replays_absence() {
    let backend = InMemoryHostedBackend::default();
    let adapter = adapter(backend, "runtime:current");
    let handle = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(3, spec()))
        .await
        .unwrap();
    let observed = adapter.runtime_inventory().await.unwrap().remove(0);

    let mut stale = observed.clone();
    stale.generation = stale.generation.checked_add(1).unwrap();
    assert!(matches!(
        adapter.reclaim_runtime(&stale).await,
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(
        adapter.runtime_inventory().await.unwrap().as_slice(),
        std::slice::from_ref(&observed)
    );

    adapter.reclaim_runtime(&observed).await.unwrap();
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    assert!(matches!(
        adapter.resources(&handle).await,
        Err(AdapterError::Unavailable(_))
    ));
    adapter.reclaim_runtime(&observed).await.unwrap();
}

#[tokio::test]
async fn new_deployment_adopts_the_exact_persisted_old_image_before_rotation() {
    let backend = InMemoryHostedBackend::default();
    let old = adapter(backend.clone(), "runtime:old");
    let handle = old
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec()))
        .await
        .unwrap();
    let recreated = adapter(backend, "runtime:new");
    assert!(recreated
        .adopt_runtime(&RuntimeAdoptionRequest::new(1, handle.clone(), spec()))
        .await
        .is_err());

    let adopted = recreated
        .adopt_runtime(
            &RuntimeAdoptionRequest::new(1, handle.clone(), spec())
                .with_expected_image("runtime:old"),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(adopted.handle, handle);
    recreated.resources(&handle).await.unwrap();
    let mut changed_spec = spec();
    changed_spec.capacity.cpu_millis += 1;
    assert!(recreated
        .adopt_runtime(
            &RuntimeAdoptionRequest::new(1, handle, changed_spec)
                .with_expected_image("runtime:old"),
        )
        .await
        .is_err());

    let replacement = recreated
        .provision_runtime(&RuntimeProvisionRequest::new(2, spec()))
        .await
        .unwrap();
    let inventory = recreated.runtime_inventory().await.unwrap();
    let new = inventory
        .iter()
        .find(|item| item.handle == replacement)
        .unwrap();
    assert_ne!(new.image_sha256, adopted.image_sha256);
}

#[tokio::test]
async fn retained_reopen_replays_exactly_and_rejects_another_home() {
    use super::memory::lifecycle_tests::{bootstrap_request, fixture};
    use super::receipt_tests::open_request;
    use crate::wire::{v4::*, FencedRequest};
    use crate::RuntimeCredential;

    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "retained-reopen"))
        .await
        .unwrap();
    let open = open_request(&receiver);
    let opened = adapter.open_agent_complete(&handle, &open).await.unwrap();
    let running = backend.snapshot(&handle).await.unwrap();
    let mut stop_origin = open.provenance.clone().unwrap();
    stop_origin.originating_fence = 2;
    let stop = FencedRequest::new_v4(
        2,
        StopAgentPayload {
            rt_op_id: "b".repeat(64),
            slot: opened.receipt.resources.agent_id.clone(),
        },
        stop_origin,
    );
    adapter.stop_agent(&handle, &stop).await.unwrap();
    let mut reopen = FencedRequest::new_v4(
        3,
        RestoreAndReopenBatchPayload {
            rt_op_id: "c".repeat(64),
            credential: CredentialPlan {
                github_public_only: false,
                value: RuntimeCredential::new("fixture-reopen-credential"),
                custody_generation: Some(2),
                github_route: None,
            },
            pending_dir_tombstones: vec![],
            agents: vec![ReopenAgent {
                agent_id: opened.receipt.resources.agent_id.clone(),
                conversation_id: opened.receipt.conversation_id.clone(),
                cwd: opened.receipt.resources.worktree_path,
                home: opened.receipt.resources.home,
                launch: open.request.launch,
            }],
        },
        MutationProvenance {
            originating_fence: 3,
            runtime: receiver,
            workspace_id: None,
        },
    );
    let before = backend.snapshot(&handle).await.unwrap();

    let mut wrong_home = reopen.clone();
    wrong_home
        .provenance
        .as_mut()
        .unwrap()
        .runtime
        .home_identity = "d".repeat(43);
    assert_eq!(
        adapter.restore_and_reopen_batch(&handle, &wrong_home).await,
        Err(AdapterError::AccessRevoked)
    );
    assert_eq!(backend.snapshot(&handle).await.unwrap(), before);

    backend.lose_next_lifecycle_response(&handle, &reopen.request.rt_op_id);
    assert!(matches!(
        adapter.restore_and_reopen_batch(&handle, &reopen).await,
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(backend.snapshot(&handle).await.unwrap(), running);

    let first = adapter
        .restore_and_reopen_batch(&handle, &reopen)
        .await
        .unwrap();
    assert_eq!(
        first.receipt.agents,
        vec![AgentReopenOutcome::Reopened(Reopened {
            agent_id: opened.receipt.resources.agent_id,
            conversation_id: opened.receipt.conversation_id,
        })]
    );
    reopen.authority_fence = 4;
    let replay = adapter
        .restore_and_reopen_batch(&handle, &reopen)
        .await
        .unwrap();
    assert_eq!(replay.authority_fence, 4);
    assert_eq!(replay.receipt, first.receipt);
    assert_eq!(backend.snapshot(&handle).await.unwrap(), running);
    reopen.request.credential.custody_generation = Some(3);
    assert!(matches!(
        adapter.restore_and_reopen_batch(&handle, &reopen).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert_eq!(backend.snapshot(&handle).await.unwrap(), running);
}

#[tokio::test]
async fn unbootstrapped_runtime_cannot_acknowledge_retained_reopen() {
    use super::memory::lifecycle_tests::fixture;
    use crate::wire::{v4::*, FencedRequest};

    let (adapter, backend, handle, receiver) = fixture().await;
    let before = backend.snapshot(&handle).await.unwrap();
    assert!(!before.credential_delivered);
    let request = FencedRequest::new_v4(
        1,
        RestoreAndReopenBatchPayload {
            rt_op_id: "c".repeat(64),
            credential: CredentialPlan {
                github_public_only: false,
                value: crate::RuntimeCredential::new("fixture-reopen-credential"),
                custody_generation: Some(1),
                github_route: None,
            },
            pending_dir_tombstones: Vec::new(),
            agents: Vec::new(),
        },
        MutationProvenance {
            originating_fence: 1,
            runtime: receiver,
            workspace_id: None,
        },
    );
    assert!(matches!(
        adapter.restore_and_reopen_batch(&handle, &request).await,
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
}
