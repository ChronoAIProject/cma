use super::*;

async fn fixture() -> (
    CorruptingBackend,
    CodexAdapter,
    RuntimeHandle,
    RuntimeIdentity,
    OpenAgentCompleteResponse,
) {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver))
        .await
        .unwrap();
    let opened = adapter
        .open_agent_complete(&handle, &open_request(&receiver))
        .await
        .unwrap();
    (backend, adapter, handle, receiver, opened)
}

#[tokio::test]
async fn reconnect_supplies_held_identity_without_changing_the_durable_open() {
    let (backend, adapter, handle, receiver, opened) = fixture().await;
    let recorded = backend.inner.snapshot(&handle).await.unwrap();
    let original = attachment(&opened.receipt);
    let conversation = opened.receipt.conversation_id.0.as_ref();
    let slot = &opened.receipt.resources.agent_id;
    let admitted = backend.mutations.lock().unwrap().len();
    let specification = SandboxSpec {
        sandbox_id: receiver.sandbox_id,
        ..SandboxSpec::default()
    };
    drop(adapter);
    for fence in 2..=4 {
        let restarted = CodexAdapter::with_backend(backend.clone(), CodexSandboxSpec::default());
        let adopted = restarted.provision(&specification).await.unwrap();
        assert_eq!(adopted, handle);
        let (updates, _receiver) = mpsc::channel(4);
        let channel = restarted
            .reconnect_agent(
                &handle,
                fence,
                &original,
                original.options.permission,
                conversation,
                updates,
            )
            .await
            .unwrap();
        assert_eq!(channel.conversation_id.as_deref(), Some(conversation));
        let snapshot = backend.inner.snapshot(&handle).await.unwrap();
        assert_eq!(snapshot.agents[slot], opened.receipt.conversation_id);
        assert_eq!(snapshot, recorded);
        assert_eq!(backend.mutations.lock().unwrap().len(), admitted);
    }
    assert_eq!(
        &*backend.attachments.lock().unwrap(),
        &[
            (2, conversation.into()),
            (3, conversation.into()),
            (4, conversation.into()),
        ]
    );
    assert!(original.resume_conversation.is_none());
    assert!(original.has_valid_sha256());

    let adapter = CodexAdapter::with_backend(backend, CodexSandboxSpec::default());
    assert_eq!(adapter.provision(&specification).await.unwrap(), handle);
    for invalid in ["", " ", "conversation\n", "other-conversation"] {
        let (updates, _receiver) = mpsc::channel(4);
        rejected(
            adapter
                .reconnect_agent(
                    &handle,
                    5,
                    &original,
                    original.options.permission,
                    invalid,
                    updates,
                )
                .await,
        );
    }
    let mut resumed = original;
    resumed.resume_conversation = Some("another-conversation".into());
    let (updates, _receiver) = mpsc::channel(4);
    rejected(
        adapter
            .reconnect_agent(
                &handle,
                5,
                &resumed,
                resumed.options.permission,
                conversation,
                updates,
            )
            .await,
    );
}

#[tokio::test]
async fn reconnect_never_reinterprets_general_rejection_or_ambiguous_response() {
    let (backend, adapter, handle, _, opened) = fixture().await;
    let recorded = backend.inner.snapshot(&handle).await.unwrap();
    let original = attachment(&opened.receipt);
    let conversation = opened.receipt.conversation_id.0.as_ref();
    let mutation_count = backend.mutations.lock().unwrap().len();
    for (index, error) in [
        AdapterError::Rejected("permission_denied: mutation_authority_conflict".into()),
        AdapterError::Unavailable("attachment response lost".into()),
    ]
    .into_iter()
    .enumerate()
    {
        *backend.attach_error.lock().unwrap() = Some(error.clone());
        let (updates, _receiver) = mpsc::channel(4);
        let result = adapter
            .reconnect_agent(
                &handle,
                3,
                &original,
                original.options.permission,
                conversation,
                updates,
            )
            .await;
        assert_eq!(result.err(), Some(error));
        let attempts = backend.attachments.lock().unwrap();
        assert_eq!(attempts.len(), index + 1);
        assert_eq!(attempts[index], (3, conversation.into()));
        assert_eq!(backend.mutations.lock().unwrap().len(), mutation_count);
    }
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), recorded);
}

#[tokio::test]
async fn retained_reconnect_rejects_another_workspace_or_fence() {
    let (backend, adapter, handle, _, opened) = fixture().await;
    let conversation = opened.receipt.conversation_id.0.as_ref();
    let original = attachment(&opened.receipt);
    let mut altered = original.clone();
    altered.options.working_directory.push_str("-other");
    let (updates, _receiver) = mpsc::channel(4);
    rejected(
        adapter
            .reconnect_agent(
                &handle,
                3,
                &altered,
                altered.options.permission,
                conversation,
                updates,
            )
            .await,
    );

    let (updates, _receiver) = mpsc::channel(4);
    adapter
        .reconnect_agent(
            &handle,
            3,
            &original,
            original.options.permission,
            conversation,
            updates,
        )
        .await
        .unwrap();
    let (updates, _receiver) = mpsc::channel(4);
    assert_eq!(
        adapter
            .reconnect_agent(
                &handle,
                2,
                &original,
                original.options.permission,
                conversation,
                updates
            )
            .await
            .err(),
        Some(AdapterError::StaleFence { current_fence: 3 }),
    );
    assert_eq!(
        backend.inner.snapshot(&handle).await.unwrap().agents.len(),
        1
    );
}

#[tokio::test]
async fn restart_requires_the_original_boot_and_conversation() {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver))
        .await
        .unwrap();
    let open = open_request(&receiver);
    let opened = adapter.open_agent_complete(&handle, &open).await.unwrap();
    let options = opened.receipt.resources;
    let conversation = opened.receipt.conversation_id;
    let mut request = envelope(
        &receiver,
        2,
        Some("workspace-id"),
        RestartAgentPayload {
            rt_op_id: operation_id("restart-fixture"),
            agent: ReopenAgent {
                agent_id: options.agent_id.clone(),
                conversation_id: conversation.clone(),
                cwd: options.worktree_path,
                home: options.home,
                launch: open.request.launch,
            },
        },
    );
    let running = backend.inner.snapshot(&handle).await.unwrap();
    let mut wrong_boot = request.clone();
    let boot_id = &mut wrong_boot.provenance.as_mut().unwrap().runtime.boot_id;
    *boot_id = if *boot_id == "b".repeat(32) {
        "c".repeat(32)
    } else {
        "b".repeat(32)
    };
    let before_dispatch = backend.mutations.lock().unwrap().len();
    assert_eq!(
        adapter.restart_agent(&handle, &wrong_boot).await,
        Err(AdapterError::AccessRevoked)
    );
    assert_eq!(backend.mutations.lock().unwrap().len(), before_dispatch + 1);
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), running);
    assert!(matches!(
        adapter.restart_agent(&handle, &request).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert_eq!(backend.mutations.lock().unwrap().len(), before_dispatch + 2);
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), running);

    let stop = envelope(
        &receiver,
        3,
        Some("workspace-id"),
        StopAgentPayload {
            rt_op_id: operation_id("restart-fixture-stop"),
            slot: options.agent_id.clone(),
        },
    );
    adapter.stop_agent(&handle, &stop).await.unwrap();
    let stopped = backend.inner.snapshot(&handle).await.unwrap();
    request.authority_fence = 4;
    request.provenance.as_mut().unwrap().originating_fence = 4;
    request.request.rt_op_id = operation_id("restart-wrong-conversation");
    request.request.agent.conversation_id = crate::ConversationId::new("different-conversation");
    rejected(adapter.restart_agent(&handle, &request).await);
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), stopped);

    request.authority_fence = 5;
    request.provenance.as_mut().unwrap().originating_fence = 5;
    request.request.rt_op_id = operation_id("restart-retained-conversation");
    request.request.agent.conversation_id = conversation.clone();
    let receipt = adapter.restart_agent(&handle, &request).await.unwrap();
    assert_eq!(receipt.authority_fence, 5);
    assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
    assert_eq!(
        receipt.receipt.reopened,
        Reopened {
            agent_id: options.agent_id,
            conversation_id: conversation,
        }
    );
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), running);
}
