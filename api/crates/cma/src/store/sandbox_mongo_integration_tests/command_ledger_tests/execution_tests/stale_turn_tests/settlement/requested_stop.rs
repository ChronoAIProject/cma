use super::*;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_sealed_stop_releases_both_commands_once() {
    Box::pin(exercise_settlement(
        false,
        EARLIER_ROWS,
        None,
        Some(Race::ConfirmedStop { plain: false }),
        false,
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_sealed_plain_stop_releases_both_commands_once() {
    Box::pin(exercise_settlement(
        false,
        EARLIER_ROWS,
        None,
        Some(Race::ConfirmedStop { plain: true }),
        false,
    ))
    .await;
}

pub(super) async fn settle(
    store: &Arc<MongoSandboxStore>,
    scan: &StaleTurnStore,
    manager: Arc<OwnershipCoordinator>,
    owner: &Arc<layer2_core::agent_ownership::Authority>,
    agent: &Agent,
    parent: &Sandbox,
    first: &AdmittedAgentCommand,
    plain: bool,
) {
    let mut command = live_request(agent, parent, "sealed-stop");
    command.envelope.command = AgentCommand::Interrupt;
    command.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    command.response_id = None;
    command.queue_capacity = 8;
    let mut audit = super::super::super::super::audit_tests::personal_audit(agent, parent);
    audit.capability = layer2_core::resource_access::ResourceCapability::OperateAgent;
    audit.observations[0].capabilities = vec![audit.capability];
    command.admission_audit = Some(audit);
    let stop = if plain {
        record(store.reserve_command(command).await.unwrap())
            .receipt
            .envelope
            .command_id
    } else {
        store
            .reserve_targeted_control(TargetedControlReservation {
                command,
                target: TargetedResponse {
                    response_id: first.receipt.response_id.clone().unwrap(),
                    turn_sequence: agent.conversation.active_turn.unwrap(),
                },
                observed_agent_revision: agent.revision,
                revision_policy: Default::default(),
                agent_created_at: agent.created_at.clone(),
                retry_deadline: None,
            })
            .await
            .unwrap()
            .binding
            .command_id
    };
    let input = ConversationInputSender::spawn(2, |_| async { Ok(()) });
    let (execution, writes) = fixture_interruptible_command_execution(store, agent, input);
    let worker = AgentCommandWorker::new(store.clone(), execution, "stop-worker".into()).unwrap();
    owner.run(worker.run_one(&stop)).await.unwrap().unwrap();
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    let row = store
        .agent_commands
        .find_one(doc! {"_id": stop.as_str()})
        .await
        .unwrap()
        .unwrap();
    let now = DateTime::from_millis(DateTime::now().timestamp_millis() + 60_000);
    let candidate = Candidate::from_row(&row, now).expect("dispatched stop");
    Box::pin(crate::sandbox::assert_unsealed_probe(
        store.clone(),
        manager,
        owner,
        &candidate,
        now,
    ))
    .await;
    let mut reading = candidate.reading();
    let Observation::Quiet { evidence, .. } = scan
        .observe_for_terminal(&candidate, now, &mut reading)
        .await
        .unwrap()
    else {
        panic!("an exact confirmed stop remains blocked")
    };
    let target = StaleTurnSettlement::receipt_target(
        &evidence.snapshot,
        &evidence.parent,
        &evidence.command,
        &owner.token,
    )
    .unwrap();
    let seal = StaleTurnSeal {
        version: SEAL_VERSION,
        prompt_id: target.prompt().as_str().to_owned(),
        target,
        stop_receipt_id: "synthetic-seal".into(),
        output: SealedOutput::Through {
            source: evidence
                .snapshot
                .checkpoint
                .as_ref()
                .unwrap()
                .output
                .clone()
                .unwrap(),
        },
    };
    let prepare = |seal| {
        StaleTurnSettlement::prepare_with_stop(
            evidence.snapshot.clone(),
            evidence.parent.clone(),
            evidence.command.clone(),
            owner.token.clone(),
            seal,
            layer2_core::now_rfc3339(),
            Some(stop.clone()),
        )
    };
    let mut stale = seal.clone();
    stale.target.conversation_generation += 1;
    assert!(prepare(stale).is_err());
    let mut wrong_turn = seal.clone();
    wrong_turn.target.turn_sequence += 1;
    assert!(prepare(wrong_turn).is_err());
    let proof = prepare(seal).unwrap();
    for _ in 0..2 {
        owner
            .run(scan.settle(&proof, &reading))
            .await
            .unwrap()
            .unwrap();
    }
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current.status, AgentStatus::Ready);
    assert!(current.conversation.active_turn.is_none());
    assert_eq!(
        store.get_command(&stop).await.unwrap().unwrap().status,
        AgentResponseStatus::Completed
    );
    assert_eq!(
        store
            .get_command(&first.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentResponseStatus::Cancelled
    );
    assert_eq!(writes.load(Ordering::SeqCst), 1);
}
