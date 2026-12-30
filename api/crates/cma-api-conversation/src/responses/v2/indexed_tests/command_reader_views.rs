use super::*;

#[tokio::test]
async fn command_output_projects_tools_for_the_connected_caller() {
    use crate::responses::v2::binding_tests;
    use layer2_core::sandbox::{
        agent_io::CommandOutputBinding,
        binding::{
            BindingAccessService, BindingConversation, BindingConversationState, BindingStore,
        },
        AgentOperationKind, AgentResponseObservation,
    };

    let f = fixture_turn(true).await;
    let (_, receipt) = state(&f).await;
    accept_link(&f, "viewer", ShareMode::View).await;

    let mut reservation = binding_tests::binding("fixture-binding", &"a".repeat(64));
    reservation.sandbox_id = f.agent.sandbox_id.clone();
    reservation.workspace_id = f.agent.workspace_id.clone();
    let binding = binding_tests::ready(&f.store, reservation).await;
    let mut conversation = BindingConversation::new(
        &binding,
        "fixture-conversation".into(),
        layer2_core::now_rfc3339(),
    )
    .unwrap();
    conversation.agent_id = f.agent.id.clone();
    conversation.worktree_id = f.agent.worktree_id.clone();
    f.store
        .save_binding_conversation(binding.revision, None, conversation.clone())
        .await
        .unwrap();
    conversation.state = BindingConversationState::Ready;
    conversation.revision += 1;
    f.store
        .save_binding_conversation(binding.revision, Some(1), conversation)
        .await
        .unwrap();
    let bindings = BindingAccessService::new(f.store.clone());
    let principal = bindings
        .authenticate(&binding.key_sha256)
        .await
        .unwrap()
        .unwrap();
    let request = binding_tests::request("/api/v2/responses", &principal, json!({}));
    let connected = request.extensions().get::<CallerContext>().unwrap();
    let reads = f
        .reads
        .with_resource_access(Arc::new((*f.access).clone().with_bindings(bindings)));
    let mut viewer_with_binding_credential = context("viewer");
    viewer_with_binding_credential.credential_source = connected.credential_source;
    viewer_with_binding_credential.credential = connected.credential.clone();
    assert!(matches!(
        reads
            .authorize_event_stream(&viewer_with_binding_credential, None, &f.agent.id)
            .await,
        Err(AgentReadError::NotFound)
    ));
    let command = CommandOutputBinding {
        agent_id: f.agent.id.clone(),
        command_id: receipt.command_id,
        operation_sequence: 3,
        turn_sequence: 4,
        fenced_at: AT.into(),
        operation: AgentOperationKind::SendMessage,
    };
    for (caller, includes_tools) in [(connected.clone(), true), (context("viewer"), false)] {
        let authorization = reads
            .authorize_event_stream(&caller, None, &f.agent.id)
            .await
            .unwrap();
        assert!(!authorization.is_personal_owner());
        assert_eq!(
            authorization.includes_bound_response_tools(),
            includes_tools
        );
        let ordinary = reads.with_response_logs(Some(Arc::new(Legacy {
            indexed: f.source.clone(),
            bounded: true,
            switch: AtomicBool::new(false),
        })));
        let AgentResponseObservation::Legacy(ordinary) = ordinary
            .read_response_observation::<(), _>(&authorization, 4, None, Some(&command), |_| {
                Box::pin(async { panic!("expected ordinary output") })
            })
            .await
            .ok()
            .unwrap()
        else {
            panic!("expected ordinary output");
        };
        let AgentResponseObservation::Indexed(indexed) = reads
            .read_response_observation(&authorization, 4, None, Some(&command), |source| {
                Box::pin(async move { source.source_page(3, 32).await })
            })
            .await
            .ok()
            .unwrap()
        else {
            panic!("expected indexed output");
        };
        let kinds = |entries: Vec<AgentVisibleLogEntry>| {
            entries
                .into_iter()
                .map(|entry| (entry.seq, entry.kind))
                .collect::<Vec<_>>()
        };
        let indexed = kinds(indexed);
        assert_eq!(indexed, kinds(ordinary.history));
        assert_eq!(
            indexed
                .iter()
                .any(|(_, kind)| matches!(kind, Some(AgentLogKind::ToolOutputReported { .. }))),
            includes_tools
        );
    }
}
