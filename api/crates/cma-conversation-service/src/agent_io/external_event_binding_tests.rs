use super::external_event_read::ExternalEventReader;
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    resource_access::ResourceAccessService,
    sandbox::{
        agent_io::*,
        binding::BindingAccessService,
        store::AgentStore,
        command_test_support::binding_fixture::{
            LocalAuthority, attach, context, delete, fixture, ready_conversation, ready_successor,
            request, reset_request,
        },
    },
};
use std::sync::Arc;

#[tokio::test]
async fn external_event_is_atomic_immutable_and_confined_to_current_binding() {
    let f = fixture();
    let binding = f.ready().await;
    let conversation = ready_conversation(&f, &binding).await;
    let bindings = BindingAccessService::new(f.store.clone());
    let authority = Arc::new(LocalAuthority(bindings.clone()));
    let access = Arc::new(
        ResourceAccessService::new(f.store.clone(), authority.clone())
            .with_bindings(bindings.clone()),
    );
    let commands = AgentCommandService::new(f.store.clone(), access.clone(), authority);
    let reader = ExternalEventReader::new(&commands);
    let mut first = request(&f, &bindings, &access, "event-one").await;
    attach(&mut first);
    let mut other = first.clone();
    other.key_sha256 = command_key_digest("event-other-key").unwrap();
    other.envelope.command_id = AgentCommandId::generate();
    other.response_id = Some(AgentResponseId::generate());
    let (a, b) = tokio::join!(
        f.store.reserve_command(first.clone()),
        f.store.reserve_command(other)
    );
    assert!(a.is_ok());
    assert_eq!(b, Err(CommandLedgerError::IdempotencyConflict));
    assert!(matches!(
        f.store.reserve_command(first.clone()).await,
        Ok(CommandReservationResult::Existing(_))
    ));
    let principal = bindings
        .authenticate(&f.key.sha256())
        .await
        .unwrap()
        .unwrap();
    let expected = first.envelope.command.external_event().unwrap();
    let read = reader
        .external_event_context(
            &context(&principal),
            None,
            &conversation.agent_id,
            &binding.binding_id,
            "scoped-conversation",
            "event",
        )
        .await
        .unwrap();
    assert_eq!(&read, expected);
    let mut changed = first.clone();
    let AgentCommand::Message { input, .. } = &mut changed.envelope.command else {
        unreachable!()
    };
    let AgentContent::ExternalEvent { context: edited } = &mut input.content[1] else {
        unreachable!()
    };
    edited.payload["nested"]["keep"] = false.into();
    changed.envelope.request_fingerprint = changed.envelope.command.fingerprint().unwrap();
    assert_eq!(
        f.store.reserve_command(changed).await,
        Err(CommandLedgerError::IdempotencyConflict)
    );
    assert!(reader
        .external_event_context(
            &context(&principal),
            None,
            &conversation.agent_id,
            "foreign-binding",
            "scoped-conversation",
            "event"
        )
        .await
        .is_err());
    let mut no_proof = first.clone();
    no_proof.binding = None;
    assert_eq!(
        f.store.reserve_command(no_proof).await,
        Err(CommandLedgerError::Invalid)
    );
    f.service
        .retire(&f.caller, &binding.binding_id)
        .await
        .unwrap();
    assert!(reader
        .external_event_context(
            &context(&principal),
            None,
            &conversation.agent_id,
            &binding.binding_id,
            "scoped-conversation",
            "event"
        )
        .await
        .is_err());
    let retained = f
        .store
        .get_external_event_command(&first.envelope.external_event_key().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        retained.receipt.envelope.command.external_event(),
        Some(expected)
    );
}

#[tokio::test]
async fn reset_fences_racing_admission_and_external_event_identity_survives_agents() {
    let f = fixture();
    let binding = f.ready().await;
    let old = ready_conversation(&f, &binding).await;
    let bindings = BindingAccessService::new(f.store.clone());
    let authority = Arc::new(LocalAuthority(bindings.clone()));
    let access = Arc::new(
        ResourceAccessService::new(f.store.clone(), authority.clone())
            .with_bindings(bindings.clone()),
    );
    let commands = AgentCommandService::new(f.store.clone(), access.clone(), authority);
    let reader = ExternalEventReader::new(&commands);
    let mut admitted = request(&f, &bindings, &access, "pre-reset").await;
    attach(&mut admitted);
    let result = f.store.reserve_command(admitted.clone()).await.unwrap();
    assert!(matches!(result, CommandReservationResult::Created(_)));
    let mut racing = request(&f, &bindings, &access, "racing").await;
    attach(&mut racing);
    racing
        .envelope
        .command
        .external_event_mut()
        .unwrap()
        .event_id = "racing".into();
    racing.envelope.request_fingerprint = racing.envelope.command.fingerprint().unwrap();
    delete(&f, &old).await;
    let reset = reset_request(&binding, &old, "reset");
    let (reset, race) = tokio::join!(
        f.service.reset_conversation(&f.caller, reset, true),
        f.store.reserve_command(racing.clone())
    );
    let receipt = reset.unwrap();
    assert!(matches!(
        race,
        Err(CommandLedgerError::Conflict | CommandLedgerError::NotAdmissible)
    ));
    assert_eq!(
        f.store.reserve_command(racing.clone()).await,
        Err(CommandLedgerError::Conflict)
    );
    // Resolution can predate reset while resource authorization observes the new
    // parent revision. The in-transaction head check must still refuse the old Agent.
    racing.binding.as_mut().unwrap().binding = f.binding().await;
    racing.expected_agent_revision = f
        .store
        .get_agent(&old.agent_id)
        .await
        .unwrap()
        .unwrap()
        .revision;
    assert_eq!(
        f.store.reserve_command(racing).await,
        Err(CommandLedgerError::Conflict)
    );
    let (materialized, _) = f
        .service
        .ensure_conversation(&f.caller, &binding.binding_id, "scoped-conversation")
        .await
        .unwrap();
    let successor = ready_successor(&f, &materialized).await;
    assert_eq!(successor.agent_id, receipt.head.successor.agent_id);
    let mut replay = request(&f, &bindings, &access, "pre-reset").await;
    attach(&mut replay);
    replay
        .envelope
        .command
        .external_event_mut()
        .unwrap()
        .provider_conversation_id = Some(successor.conversation_id.clone());
    replay.envelope.request_fingerprint = replay.envelope.command.fingerprint().unwrap();
    assert_eq!(
        admitted.envelope.external_event_key(),
        replay.envelope.external_event_key()
    );
    assert_eq!(
        f.store.reserve_command(replay.clone()).await,
        Err(CommandLedgerError::IdempotencyConflict)
    );
    let principal = bindings
        .authenticate(&f.key.sha256())
        .await
        .unwrap()
        .unwrap();
    let retained = reader
        .external_event_context_for_source(
            &context(&principal),
            None,
            &binding.binding_id,
            "scoped-conversation",
            "event",
        )
        .await
        .unwrap();
    assert_eq!(
        &retained,
        admitted.envelope.command.external_event().unwrap()
    );
    // Gateway-queued input has no prior CMA command. Its first admission selects the successor.
    replay
        .envelope
        .command
        .external_event_mut()
        .unwrap()
        .event_id = "queued-before-reset".into();
    replay.envelope.request_fingerprint = replay.envelope.command.fingerprint().unwrap();
    replay.key_sha256 = command_key_digest("queued-before-reset").unwrap();
    let (a, b) = tokio::join!(
        f.store.reserve_command(replay.clone()),
        f.store.reserve_command(replay)
    );
    assert!(matches!(a.unwrap(), CommandReservationResult::Created(_)));
    assert!(matches!(b.unwrap(), CommandReservationResult::Existing(_)));
    let old_command = f
        .store
        .get_external_event_command(&admitted.envelope.external_event_key().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old_command.receipt.envelope.agent_id, old.agent_id);
}
