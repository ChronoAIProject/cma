use super::*;
use layer2_core::resource_access::{
    CallerContext, CredentialContext, CredentialSource, ResourceAccessService,
};
use layer2_core::{Authorization, Caller, Capability};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn control_receipt_lookup_is_read_only_for_existing_and_missing() {
    let (client, name) = database("targeted_receipt_observation").await;
    let (store, agent, intent, source) = composed(&name, &client).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    let (mut worktree, _) = worktree_and_agent(&parent.id);
    worktree.id = agent.worktree_id.clone();
    worktree.workspace_id = workspace.id.clone();
    worktree.agent_id = Some(agent.id.clone());
    store.create_workspace(workspace).await.unwrap();
    store.create_worktree(worktree).await.unwrap();
    let store = Arc::new(store);
    let authority = Arc::new(super::public::Authority);
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let service = AgentCommandService::new(store.clone(), access, authority);
    let context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(
            agent.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: agent.owner.clone(),
            credential_id: "fixture".into(),
        },
        actor: intent.command.envelope.actor.clone(),
        memberships: vec![],
    };
    let original = TargetedControlSubmission {
        agent_id: agent.id.clone(),
        target: intent.target.clone(),
        expected_agent_revision: intent.command.expected_agent_revision,
        command: AgentCommand::Interrupt,
        idempotency_key: "targeted".into(),
    };
    assert_eq!(
        command_key_digest(&original.idempotency_key).unwrap(),
        intent.command.key_sha256
    );
    let reader = cma_conversation_service::TargetedControlReceiptReader::new(&service);
    let observe = || {
        reader.observe_control_receipt(
            &context,
            "fixture",
            original.clone(),
            Instant::now() + Duration::from_secs(2),
        )
    };
    let scope = intent.command.scope();
    let key = &intent.command.key_sha256;
    let before = snapshot(&store).await;
    assert_eq!(store.read_control_receipt(&scope, key).await.unwrap(), None);
    assert_eq!(observe().await.unwrap(), None);
    assert_eq!(snapshot(&store).await, before);

    // Publish the exact receipt after the first observation, simulating an
    // original commit that was not yet visible when the caller checked.
    let saved = intent
        .bind(
            intent
                .command
                .record(2, 1, Some(intent.target.turn_sequence))
                .unwrap(),
            &source,
        )
        .unwrap();
    let mut document = crate::store::agent_commands::records::document(&saved.record).unwrap();
    document.insert(
        "explicit_control",
        mongodb::bson::serialize_to_bson(&saved.binding).unwrap(),
    );
    store.agent_commands.insert_one(document).await.unwrap();
    let next = finish_and_start(&store, &agent, &source).await;
    assert_ne!(
        next.conversation.active_turn,
        Some(intent.target.turn_sequence)
    );
    assert!(store
        .get_command(&source.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap()
        .status
        .is_terminal());
    let before = snapshot(&store).await;
    assert_eq!(
        store.read_control_receipt(&scope, key).await.unwrap(),
        Some(saved.clone())
    );
    let recovered = observe().await.unwrap().unwrap();
    assert_eq!(
        recovered.control.receipt.command_id,
        saved.binding.command_id
    );
    assert_eq!(
        recovered.expected_agent_revision,
        original.expected_agent_revision
    );
    assert_eq!(recovered.target, original.target);
    assert_eq!(snapshot(&store).await, before);

    for invalid in [
        doc! { "$unset": { "explicit_control": 1 } },
        doc! { "$set": { "explicit_control": { "schema_version": 999 } } },
    ] {
        store
            .agent_commands
            .update_one(doc! { "_id": saved.binding.command_id.as_str() }, invalid)
            .await
            .unwrap();
        let before = snapshot(&store).await;
        assert_eq!(
            store.read_control_receipt(&scope, key).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert!(matches!(
            observe().await,
            Err(CommandAdmissionError::Ledger(CommandLedgerError::Corrupt))
        ));
        assert_eq!(snapshot(&store).await, before);
    }
    client.database(&name).drop().await.unwrap();
}
