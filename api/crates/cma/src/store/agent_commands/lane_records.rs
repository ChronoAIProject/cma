use layer2_core::sandbox::agent_io::{CommandLane, CommandLedgerError};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus, MajorOpKind};
use mongodb::bson::{doc, Bson, Document};

use super::super::sandbox_mongo::{record_bson, require_version, signed, DOCUMENT_SCHEMA_VERSION};

pub(super) fn invalid_counters(document: &Document) -> bool {
    document.get_i64("last_order").is_ok_and(|order| order < 1)
        || document.get_i64("next_fence").is_ok_and(|fence| fence < 1)
}

pub(in crate::store) fn read(
    document: &Document,
    agent_id: &str,
) -> Result<CommandLane, CommandLedgerError> {
    require_version(document).map_err(|_| CommandLedgerError::Corrupt)?;
    if document.get_str("_id").ok() != Some(agent_id) {
        return Err(CommandLedgerError::Corrupt);
    }
    let last_order = document
        .get_i64("last_order")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let next_fence = match document.get("next_fence") {
        None => 1,
        Some(Bson::Int64(value)) => *value,
        _ => return Err(CommandLedgerError::Corrupt),
    };
    if last_order < 1 || next_fence < 1 {
        return Err(CommandLedgerError::Corrupt);
    }
    let lease = match document.get("lease") {
        None | Some(Bson::Null) => None,
        Some(value) => Some(
            mongodb::bson::deserialize_from_bson::<layer2_core::sandbox::agent_io::CommandLease>(
                value.clone(),
            )
            .map_err(|_| CommandLedgerError::Corrupt)?,
        ),
    };
    if lease.as_ref().is_some_and(|lease| {
        lease.claim.agent_id.as_str() != agent_id
            || lease.claim.fence == 0
            || lease.claim.fence >= next_fence as u64
            || layer2_core::seconds_from_rfc3339(&lease.expires_at).is_none()
    }) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(CommandLane {
        last_order: last_order as u64,
        next_fence: next_fence as u64,
        lease,
    })
}

pub(super) fn fields(lane: &CommandLane) -> Result<Document, CommandLedgerError> {
    Ok(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "last_order": signed(lane.last_order, "command order").map_err(|_| CommandLedgerError::Corrupt)?,
        "next_fence": signed(lane.next_fence, "command fence").map_err(|_| CommandLedgerError::Corrupt)?,
        "lease": record_bson(&lane.lease).map_err(|_| CommandLedgerError::Corrupt)?,
    })
}

pub(super) fn require_destructive_settlement(
    agent: &Document,
    op_id: &str,
) -> Result<(), CommandLedgerError> {
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        agent
            .get_document("op_lease")
            .map_err(|_| CommandLedgerError::StaleClaim)?
            .clone(),
    )
    .map_err(|_| CommandLedgerError::Corrupt)?;
    let status: AgentStatus = mongodb::bson::deserialize_from_bson(
        agent
            .get("status")
            .ok_or(CommandLedgerError::Corrupt)?
            .clone(),
    )
    .map_err(|_| CommandLedgerError::Corrupt)?;
    if op_id.is_empty()
        || lease.op_id != op_id
        || !matches!(
            (lease.op_kind, status),
            (
                MajorOpKind::StopAgent,
                AgentStatus::Stopping | AgentStatus::Stopped
            ) | (
                MajorOpKind::DeleteAgent
                    | MajorOpKind::RemoveWorkspace
                    | MajorOpKind::RetireSandbox,
                AgentStatus::Deleting | AgentStatus::Deleted
            )
        )
    {
        return Err(CommandLedgerError::StaleClaim);
    }
    Ok(())
}

#[cfg(test)]
pub(super) async fn take_over_fixture_lease(
    store: &super::MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    id: &layer2_core::SandboxId,
    lease: &ActiveOpLease,
) -> ActiveOpLease {
    use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
    let next = lease
        .take_over("successor".into(), lease.lease_until_ms)
        .unwrap();
    let fields = mongodb::bson::serialize_to_document(&next).unwrap();
    let result = preempt_with_fence(&store.sandboxes, tx, id.as_str(), fields, doc! {})
        .await
        .unwrap();
    assert_eq!(
        result,
        PreemptionOutcome::Applied {
            fence: next.op_fence
        }
    );
    next
}

#[cfg(test)]
pub(super) async fn exercise_destructive_settlement() {
    use super::records::{CommandCutoff, CommandSettlementTarget, Interrupted, UNFINISHED};
    use super::ApplyError;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
    use layer2_core::sandbox::agent_io::AgentCommandStore as _;
    use layer2_core::sandbox::store::SandboxStore as _;

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_settlement");
    let mut agent = ready_agent(&parent, "agt_command_settlement");
    use layer2_core::RuntimeCapabilities;
    use layer2_core::RuntimeCapability::{Conversation, Interrupt, Usage};
    agent.capabilities = RuntimeCapabilities::new([Conversation, Usage, Interrupt]);
    let at = agent.updated_at.as_str();
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, at).await;
    configure_test_budget(&store, &agent.owner, 600).await;
    let owner_filter = doc! {"_id": format!("owner:{}", agent.owner)};
    let mut command_ids = Vec::new();
    for state in UNFINISHED {
        let mut intent = request(&agent, &parent, state);
        intent.queue_capacity = 16;
        let command = record(store.reserve_command(intent).await.unwrap());
        let id = command.receipt.envelope.command_id;
        store
            .agent_commands
            .update_one(
                doc! { "_id":id.as_str() },
                doc! { "$set": { "status": state, "record.status": state } },
            )
            .await
            .unwrap();
        command_ids.push(id);
    }
    let settle = |op_id, op_fence| CommandSettlementTarget {
        previous_agent: &agent,
        op_id,
        op_fence,
    };
    let cutoff = || CommandCutoff {
        event_cursor: agent.conversation.last_seq,
        at,
    };
    let turn =
        ActiveOpLease::successor(None, "turn".into(), MajorOpKind::Turn, "member".into(), 10)
            .unwrap();
    let stop = ActiveOpLease::successor(
        Some(&turn),
        "stop".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        20,
    )
    .unwrap();
    let stop_mutation = super::mongo_contracts::stop_agent_mutation(&agent, at);
    for commit in [false, true] {
        let mut tx = client.start_session().await.unwrap();
        start_transaction(&mut tx).await.unwrap();
        for (lease, mutation) in [(&turn, doc! {}), (&stop, stop_mutation.clone())] {
            assert_eq!(
                preempt_with_fence(
                    &store.agents,
                    &mut tx,
                    agent.id.as_str(),
                    mongodb::bson::serialize_to_document(lease).unwrap(),
                    mutation,
                )
                .await
                .unwrap(),
                PreemptionOutcome::Applied {
                    fence: lease.op_fence
                },
            );
            if lease.op_kind == MajorOpKind::Turn {
                assert!(matches!(
                    store
                        .settle_unfinished(
                            &mut tx,
                            settle(&lease.op_id, lease.op_fence),
                            cutoff(),
                            Interrupted
                        )
                        .await,
                    Err(ApplyError::Domain(CommandLedgerError::StaleClaim))
                ));
                assert_eq!(
                    store
                        .agent_commands
                        .count_documents(doc! {"status": {"$in": UNFINISHED}},)
                        .session(&mut tx)
                        .await
                        .unwrap(),
                    command_ids.len() as u64
                );
                let budget = store
                    .model_budget
                    .find_one(owner_filter.clone())
                    .session(&mut tx)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    budget
                        .get_document("record")
                        .unwrap()
                        .get_i64("reserved")
                        .unwrap(),
                    600
                );
            }
        }
        assert!(matches!(
            store
                .settle_unfinished(
                    &mut tx,
                    settle(&stop.op_id, turn.op_fence),
                    cutoff(),
                    Interrupted
                )
                .await,
            Err(ApplyError::Domain(CommandLedgerError::StaleClaim))
        ));
        assert_eq!(
            store
                .settle_unfinished(
                    &mut tx,
                    settle(&stop.op_id, stop.op_fence),
                    cutoff(),
                    Interrupted
                )
                .await
                .unwrap(),
            command_ids.len() as u64,
        );
        assert_eq!(
            store
                .settle_unfinished(
                    &mut tx,
                    settle(&stop.op_id, stop.op_fence),
                    cutoff(),
                    Interrupted
                )
                .await
                .unwrap(),
            0,
        );
        if commit {
            assert!(matches!(
                commit_transaction(&mut tx).await,
                CommitOutcome::Committed
            ));
        } else {
            tx.abort_guarded().await.unwrap();
        }
        for id in &command_ids {
            let observed = store.get_command(id).await.unwrap().unwrap();
            assert_eq!(observed.status.is_terminal(), commit);
            assert_eq!(observed.revision, if commit { 2 } else { 1 });
        }
        let budget = store
            .model_budget
            .find_one(owner_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            budget
                .get_document("record")
                .unwrap()
                .get_i64("reserved")
                .unwrap(),
            if commit { 0 } else { 600 }
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[cfg(test)]
pub(super) async fn configure_test_budget(
    store: &super::MongoSandboxStore,
    owner: &layer2_core::SubjectId,
    owner_day_limit: u64,
) {
    use layer2_core::budget::{
        BudgetPolicy, BudgetSettings, OwnerBudgetPolicy, PlatformBudgetPolicy,
    };
    use layer2_core::PlatformSettings;
    use mongodb::bson::serialize_to_bson;

    let settings = PlatformSettings {
        model_budget: BudgetSettings {
            enabled: true,
            platform: Some(PlatformBudgetPolicy {
                period_cap: 10_000,
                period_start: "2026-01-01T00:00:00Z".into(),
                period_end: "2100-01-01T00:00:00Z".into(),
                warning_percent: 80,
                stop_percent: 100,
                protected_reserve: 0,
                lag_allowance: 0,
                cloud: None,
            }),
            owners: vec![OwnerBudgetPolicy {
                owner: owner.clone(),
                policy: BudgetPolicy {
                    owner_day_limit,
                    turn_limit: 100,
                    max_calls_per_turn: 10,
                    day_timezone: "UTC".into(),
                    input_token_units: 1,
                    output_token_units: 1,
                    max_unobserved_units: 1,
                    usage_timeout_seconds: 60,
                },
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    store
        .budget_settings
        .replace_one(
            doc! {"_id": "platform"},
            doc! {
                "_id": "platform",
                "revision": 1_i64,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "settings": serialize_to_bson(&settings).unwrap(),
            },
        )
        .upsert(true)
        .await
        .unwrap();
}

#[cfg(test)]
pub(super) async fn exercise_startup_release() {
    use super::{records, ApplyError};
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome,
    };
    use layer2_core::admission::AdmissionCause;
    use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
    use layer2_core::sandbox::{store::SandboxStore as _, AgentStatus};
    use layer2_core::{RuntimeCapabilities, RuntimeCapability};

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_startup");
    let mut agent = ready_agent(&parent, "agt_command_startup");
    agent.status = AgentStatus::Starting;
    agent.capabilities = RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Interrupt,
        RuntimeCapability::Usage,
    ]);
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    configure_test_budget(&store, &agent.owner, 1000).await;
    let intent = request(&agent, &parent, "first-command");
    let first = ActiveOpLease::successor(
        None,
        "initial-startup".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        10,
    )
    .unwrap();
    let second = ActiveOpLease::successor(
        Some(&first),
        "other-startup".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        20,
    )
    .unwrap();
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            mongodb::bson::serialize_to_document(&first).unwrap(),
            doc! {},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: first.op_fence
        },
    );
    let command = record(
        store
            .reserve_startup(&mut tx, &intent, AdmissionCause::Fresh)
            .await
            .unwrap(),
    );
    let command_id = &command.receipt.envelope.command_id;
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));

    start_transaction(&mut tx).await.unwrap();
    let hold = format!("command:{command_id}");
    let failure = CommandFailure {
        code: CommandFailureCode::RuntimeUnavailable,
        at: agent.updated_at.clone(),
    };
    let mut failed_agent = agent.clone();
    failed_agent
        .transition(AgentStatus::Failed, failure.at.clone(), None)
        .unwrap();
    let mut fields = crate::store::agents::agent_replacement_fields(&failed_agent).unwrap();
    fields.insert(
        "startup_command",
        mongodb::bson::serialize_to_bson(&command.receipt).unwrap(),
    );
    fields.insert("startup_command_hold", &hold);
    assert_eq!(
        transition_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            first.op_fence,
            "starting",
            doc! {"$set": fields},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    assert!(matches!(
        store
            .settle_startup_failure(&mut tx, first.op_fence, &command.receipt, None, &failure)
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
    ));
    for _ in 0..2 {
        store
            .settle_startup_failure(
                &mut tx,
                first.op_fence,
                &command.receipt,
                Some(&hold),
                &failure,
            )
            .await
            .unwrap();
    }
    let failed = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    let failed = records::read(&failed).unwrap();
    assert_eq!(failed.receipt, command.receipt);
    assert_eq!(failed.revision, command.revision + 1);
    assert_eq!(failed.work.failure, Some(failure));
    let settled_hold = store
        .model_budget
        .find_one(doc! {"_id": &hold})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert!(settled_hold
        .get_document("record")
        .unwrap()
        .get_document("reservation")
        .unwrap()
        .get_bool("settled")
        .unwrap());
    tx.abort_guarded().await.unwrap();

    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            mongodb::bson::serialize_to_document(&second).unwrap(),
            doc! {"$set": {"status": "ready"}},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: second.op_fence
        },
    );
    assert!(matches!(
        store
            .reserve_startup(&mut tx, &intent, AdmissionCause::Fresh)
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim))
    ));
    assert!(matches!(
        store
            .release_startup(&mut tx, &agent.id, command_id, second.op_fence)
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
    ));
    tx.abort_guarded().await.unwrap();

    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        transition_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            first.op_fence,
            "starting",
            doc! {"$set": {"status": "ready"}}
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    for _ in 0..2 {
        store
            .release_startup(&mut tx, &agent.id, command_id, first.op_fence)
            .await
            .unwrap();
    }
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let row = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let released = records::read(&row).unwrap();
    assert_eq!(row.get_str("status").unwrap(), "queued");
    assert_eq!(released.revision, command.revision + 1);
    assert_eq!(released.receipt, command.receipt);
    client.database(&name).drop().await.unwrap();
}
