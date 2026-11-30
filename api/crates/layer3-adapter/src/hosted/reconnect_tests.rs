use super::*;

async fn fixture() -> (
    CorruptingBackend,
    CodexAdapter,
    RuntimeHandle,
    OpenAgentCompleteResponse,
) {
    let backend = CorruptingBackend::default();
    let adapter = CodexAdapter::with_backend(backend.clone(), CodexSandboxSpec::default());
    let (handle, receiver) = provision(&adapter).await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver))
        .await
        .unwrap();
    let opened = adapter
        .open_agent_complete(&handle, &open_request(&receiver))
        .await
        .unwrap();
    (backend, adapter, handle, opened)
}

#[tokio::test]
async fn reconnect_supplies_held_identity_without_changing_the_durable_open() {
    let (backend, adapter, handle, opened) = fixture().await;
    let recorded = backend.inner.snapshot(&handle).await.unwrap();
    let original = attachment(&opened.receipt);
    let conversation = opened.receipt.conversation_id.0.as_ref();
    let (updates, _receiver) = mpsc::channel(4);
    let channel = adapter
        .reconnect_agent(&handle, 2, &original, conversation, updates)
        .await
        .unwrap();
    assert_eq!(channel.conversation_id.as_deref(), Some(conversation));
    assert_eq!(
        &*backend.attachments.lock().unwrap(),
        &[(2, conversation.into())]
    );
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), recorded);
    assert!(original.resume_conversation.is_none());
    assert!(original.has_valid_sha256());

    for invalid in ["", " ", "conversation\n", "other-conversation"] {
        let (updates, _receiver) = mpsc::channel(4);
        rejected(
            adapter
                .reconnect_agent(&handle, 3, &original, invalid, updates)
                .await,
        );
    }
    let mut resumed = original;
    resumed.resume_conversation = Some("another-conversation".into());
    let (updates, _receiver) = mpsc::channel(4);
    rejected(
        adapter
            .reconnect_agent(&handle, 4, &resumed, conversation, updates)
            .await,
    );
}

#[tokio::test]
async fn reconnect_never_reinterprets_general_rejection_or_ambiguous_response() {
    let (backend, adapter, handle, opened) = fixture().await;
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
            .reconnect_agent(&handle, 3, &original, conversation, updates)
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
    let (backend, adapter, handle, opened) = fixture().await;
    let conversation = opened.receipt.conversation_id.0.as_ref();
    let original = attachment(&opened.receipt);
    let mut altered = original.clone();
    altered.options.working_directory.push_str("-other");
    let (updates, _receiver) = mpsc::channel(4);
    rejected(
        adapter
            .reconnect_agent(&handle, 3, &altered, conversation, updates)
            .await,
    );

    let (updates, _receiver) = mpsc::channel(4);
    adapter
        .reconnect_agent(&handle, 3, &original, conversation, updates)
        .await
        .unwrap();
    let (updates, _receiver) = mpsc::channel(4);
    assert_eq!(
        adapter
            .reconnect_agent(&handle, 2, &original, conversation, updates)
            .await
            .err(),
        Some(AdapterError::StaleFence { current_fence: 3 }),
    );
    assert_eq!(
        backend.inner.snapshot(&handle).await.unwrap().agents.len(),
        1
    );
}
