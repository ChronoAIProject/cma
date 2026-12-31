use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) enum Kind {
    Ordinary,
    Pair,
    Targeted,
    Edit,
    Cancel,
}

#[derive(Debug)]
pub(super) enum Outcome {
    Reserved,
    QueuedInput(QueuedInputOutcome),
}

#[derive(Clone)]
pub(super) enum Request {
    Ordinary(Box<CommandReservation>),
    Pair(Box<InterruptingMessageReservation>),
    Targeted(Box<TargetedControlReservation>),
    Edit(Box<QueuedInputReservation>),
    Cancel(Box<QueuedCancellationReservation>),
}
impl Request {
    pub async fn prepare(store: &MongoSandboxStore, kind: Kind) -> (AgentId, Self) {
        let (parent, mut agent) = fixture(store, "m1-typed-leaf").await;
        if matches!(kind, Kind::Ordinary) {
            return (
                agent.id.clone(),
                Self::Ordinary(Box::new(live_request(&agent, &parent, "leaf-ordinary"))),
            );
        }
        if matches!(kind, Kind::Pair | Kind::Targeted) {
            let previous = agent.revision;
            agent.capabilities = layer2_core::RuntimeCapabilities::new([
                layer2_core::RuntimeCapability::Conversation,
                layer2_core::RuntimeCapability::Interrupt,
            ]);
            agent.revision += 1;
            store.save_agent(previous, agent.clone()).await.unwrap();
            let pair = super::pair::prepare_pair(store, &agent, &parent).await;
            return (
                agent.id,
                match kind {
                    Kind::Pair => Self::Pair(Box::new(pair)),
                    Kind::Targeted => Self::Targeted(Box::new(pair.control)),
                    _ => unreachable!(),
                },
            );
        }
        let original = record(
            store
                .reserve_command(live_request(&agent, &parent, "queued-original"))
                .await
                .unwrap(),
        );
        let mut command = live_request(&agent, &parent, "leaf-queued");
        command.envelope.command = AgentCommand::Interrupt;
        command.envelope.request_fingerprint = command.envelope.command.fingerprint().unwrap();
        command.response_id = None;
        let cancellation = QueuedCancellationReservation {
            command,
            target: QueuedCancellationTarget {
                response_id: original.receipt.response_id.unwrap(),
                source_command_id: original.receipt.envelope.command_id,
                expected_command_revision: original.revision,
            },
            observed_agent: agent.clone().into(),
        };
        (
            agent.id,
            if matches!(kind, Kind::Edit) {
                Self::Edit(Box::new(QueuedInputReservation {
                    cancellation,
                    text: "edited once".into(),
                }))
            } else {
                Self::Cancel(Box::new(cancellation))
            },
        )
    }
    pub fn added_commands(&self) -> usize {
        if matches!(self, Self::Pair(_)) {
            2
        } else {
            1
        }
    }
    pub async fn run(&self, store: &MongoSandboxStore) -> Result<Outcome, CommandLedgerError> {
        match self {
            Self::Ordinary(r) => store
                .reserve_command(*r.clone())
                .await
                .map(|_| Outcome::Reserved),
            Self::Pair(r) => store
                .reserve_interrupting_message(*r.clone())
                .await
                .map(|_| Outcome::Reserved),
            Self::Targeted(r) => store
                .reserve_targeted_control(*r.clone())
                .await
                .map(|_| Outcome::Reserved),
            Self::Edit(r) => store
                .edit_queued_input(*r.clone())
                .await
                .map(Outcome::QueuedInput),
            Self::Cancel(r) => store
                .cancel_queued_response(*r.clone())
                .await
                .map(|_| Outcome::Reserved),
        }
    }
}

pub(super) async fn targeted_interrupt_settlement_requires_the_persisted_cutoff(recover: bool) {
    use crate::store::agent_commands::targeted_control::TurnInterruptPublication;
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let f = Fixture::new().await;
    let (prior, control) = super::pair::acknowledge_targeted_interrupt(&f.store).await;
    let agent_id = prior.id.clone();
    let control_id = &control.binding.command_id;
    let pending = f.store.get_command(control_id).await.unwrap().unwrap();
    assert_eq!(pending.status, AgentResponseStatus::InProgress);
    assert_eq!(
        f.store.reconcile_command(control_id).await.unwrap(),
        pending
    );
    assert_eq!(
        f.store.get_command(control_id).await.unwrap(),
        Some(pending)
    );
    if recover {
        super::persist_predecessor_success(&f.store, control_id).await;
    }
    let previous_update = layer2_core::seconds_from_rfc3339(&prior.updated_at).unwrap();
    let cutoff_time = std::time::UNIX_EPOCH + Duration::from_secs(previous_update + 1);
    let entry = layer2_core::sandbox::AgentLogEntry {
        agent_id: agent_id.clone(),
        seq: prior.conversation.last_seq + 1,
        appended_at: layer2_core::rfc3339_at(cutoff_time),
        kind: layer2_core::sandbox::AgentLogKind::TurnInterrupted {
            turn_sequence: control.binding.turn_sequence,
        },
    };
    let lease = ActiveOpLease::successor(
        None,
        "original-turn".into(),
        MajorOpKind::Turn,
        "member".into(),
        10,
    )
    .unwrap();
    let mut tx = f.store.client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &f.store.agents,
            &mut tx,
            agent_id.as_str(),
            mongodb::bson::serialize_to_document(&lease).unwrap(),
            doc! {},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: lease.op_fence
        },
    );
    let mut next = prior.clone();
    next.transition(
        layer2_core::sandbox::AgentStatus::Ready,
        entry.appended_at.clone(),
        None,
    )
    .unwrap();
    next.conversation.last_seq = entry.seq;
    next.conversation.active_turn = None;
    next.conversation.operation = None;
    let mut fields = crate::store::agents::agent_replacement_fields(&next).unwrap();
    fields.insert("last_seq", i64::try_from(entry.seq).unwrap());
    assert_eq!(
        transition_with_fence(
            &f.store.agents,
            &mut tx,
            agent_id.as_str(),
            lease.op_fence,
            "working",
            doc! {"$set": fields},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    let publication = || TurnInterruptPublication {
        previous_agent: &prior,
        agent_fence: lease.op_fence,
        control_id: &control.binding.command_id,
        cutoff: &entry,
    };
    let missing_cutoff = f
        .store
        .settle_targeted_interrupt(&mut tx, publication())
        .await;
    assert!(
        matches!(
            missing_cutoff,
            Err(crate::store::agent_commands::ApplyError::Domain(
                CommandLedgerError::Conflict
            ))
        ),
        "{missing_cutoff:?}"
    );
    f.store
        .agent_log
        .insert_one(crate::store::agent_log::log_document(&entry).unwrap())
        .session(&mut tx)
        .await
        .unwrap();
    let budget_key = crate::store::budget::turn_key(&prior, control.binding.turn_sequence);
    let generation = i64::try_from(prior.conversation.runtime_generation.unwrap()).unwrap();
    let wrong_budget = doc! {
        "_id": &budget_key,
        "document_schema_version": crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
        "record": {
            "owner": prior.owner.as_str(), "agent_id": agent_id.as_str(),
            "turn_sequence": i64::try_from(control.binding.turn_sequence).unwrap(),
            "runtime_generation": generation + 1,
            "reservation": {"settled": false},
        },
    };
    f.store
        .model_budget
        .insert_one(wrong_budget.clone())
        .session(&mut tx)
        .await
        .unwrap();
    let source_filter = doc! {"_id": control.binding.response_command_id.as_str()};
    let lane_filter = doc! {"_id": agent_id.as_str()};
    let original_command = f
        .store
        .agent_commands
        .find_one(source_filter.clone())
        .session(&mut tx)
        .await
        .unwrap();
    let original_lane = f
        .store
        .agent_command_orders
        .find_one(lane_filter.clone())
        .session(&mut tx)
        .await
        .unwrap();
    assert!(matches!(
        f.store
            .settle_targeted_interrupt(&mut tx, publication())
            .await,
        Err(crate::store::agent_commands::ApplyError::Domain(
            CommandLedgerError::StaleClaim
        )),
    ));
    assert_eq!(
        f.store
            .agent_commands
            .find_one(source_filter.clone())
            .session(&mut tx)
            .await
            .unwrap(),
        original_command
    );
    assert_eq!(
        f.store
            .agent_command_orders
            .find_one(lane_filter)
            .session(&mut tx)
            .await
            .unwrap(),
        original_lane
    );
    let budget_filter = doc! {"_id": &budget_key};
    assert_eq!(
        f.store
            .model_budget
            .find_one(budget_filter.clone())
            .session(&mut tx)
            .await
            .unwrap(),
        Some(wrong_budget)
    );
    f.store
        .model_budget
        .delete_one(budget_filter)
        .session(&mut tx)
        .await
        .unwrap();
    f.store
        .settle_targeted_interrupt(&mut tx, publication())
        .await
        .unwrap();
    super::assert_settlement_replay_requires_interrupted_source(
        &f.store,
        &mut tx,
        publication,
        source_filter,
    )
    .await;
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    drop(tx);
    let source = f
        .store
        .get_command(&control.binding.response_command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source.status, AgentResponseStatus::Cancelled);
    let control = f
        .store
        .get_command(&control.binding.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(control.status, AgentResponseStatus::Completed);
    assert_eq!(
        f.store.reconcile_command(control_id).await.unwrap(),
        control
    );
    let ready = f.store.get_agent(&agent_id).await.unwrap().unwrap();
    assert_eq!(
        ready.conversation.conversation_id,
        prior.conversation.conversation_id
    );
    assert!(ready.conversation.active_turn.is_none());
    super::cases::assert_completed_cutoff_reads(&f.store, &control).await;
    f.cleanup().await;
}

pub(super) async fn pause_turn_settlement_preserves_the_other_command() {
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentStatus};

    let f = Fixture::new().await;
    let (agent_id, Request::Targeted(intent)) = Request::prepare(&f.store, Kind::Targeted).await
    else {
        unreachable!();
    };
    let control = f.store.reserve_targeted_control(*intent).await.unwrap();
    let other = f
        .store
        .get_command(&control.binding.command_id)
        .await
        .unwrap()
        .unwrap();
    let previous = f.store.get_agent(&agent_id).await.unwrap().unwrap();
    let cutoff = AgentLogEntry {
        agent_id: agent_id.clone(),
        seq: previous.conversation.last_seq + 1,
        appended_at: layer2_core::now_rfc3339(),
        kind: AgentLogKind::TurnInterrupted {
            turn_sequence: control.binding.turn_sequence,
        },
    };
    let pause = ActiveOpLease::successor(
        None,
        "pause-contract".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        10,
    )
    .unwrap();
    let mut paused = previous.clone();
    paused
        .transition(AgentStatus::Paused, cutoff.appended_at.clone(), None)
        .unwrap();
    paused.conversation.active_turn = None;
    paused.conversation.operation = None;
    paused.conversation.last_seq = cutoff.seq;
    let mut fields = crate::store::agents::agent_replacement_fields(&paused).unwrap();
    fields.insert("last_seq", i64::try_from(cutoff.seq).unwrap());
    let lease = mongodb::bson::serialize_to_document(&pause).unwrap();
    let mut tx = f.store.client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    for (collection, id, mutation) in [
        (
            &f.store.sandboxes,
            previous.sandbox_id.as_str(),
            doc! {"$set": {"status": "pausing"}},
        ),
        (&f.store.agents, agent_id.as_str(), doc! {"$set": fields}),
    ] {
        assert_eq!(
            preempt_with_fence(collection, &mut tx, id, lease.clone(), mutation)
                .await
                .unwrap(),
            PreemptionOutcome::Applied {
                fence: pause.op_fence
            },
        );
    }
    assert!(matches!(
        f.store
            .settle_pause_turn(&mut tx, &pause, &previous, pause.op_fence, &cutoff)
            .await,
        Err(crate::store::agent_commands::ApplyError::Domain(
            CommandLedgerError::Conflict
        )),
    ));
    f.store
        .agent_log
        .insert_one(crate::store::agent_log::log_document(&cutoff).unwrap())
        .session(&mut tx)
        .await
        .unwrap();
    let mut wrong_generation = previous.clone();
    wrong_generation.conversation.runtime_generation = previous
        .conversation
        .runtime_generation
        .map(|generation| generation + 1);
    assert!(matches!(
        f.store
            .settle_pause_turn(&mut tx, &pause, &wrong_generation, pause.op_fence, &cutoff)
            .await,
        Err(crate::store::agent_commands::ApplyError::Domain(
            CommandLedgerError::StaleClaim
        )),
    ));
    for _ in 0..2 {
        f.store
            .settle_pause_turn(&mut tx, &pause, &previous, pause.op_fence, &cutoff)
            .await
            .unwrap();
    }
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    drop(tx);
    let source = f
        .store
        .get_command(&control.binding.response_command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source.status, AgentResponseStatus::Cancelled);
    assert_eq!(
        f.store
            .get_command(&control.binding.command_id)
            .await
            .unwrap(),
        Some(other)
    );
    f.cleanup().await;
}
