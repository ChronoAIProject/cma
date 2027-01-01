use super::*;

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
    let retained = commands
        .external_event_context_for_source(
            &binding_context(&principal),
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
