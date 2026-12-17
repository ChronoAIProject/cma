use super::*;
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::AgentConversationStore;
use layer3_adapter::{PromptResponse, RuntimeOutputReceipt, RuntimeOutputSource, TurnStopReason};
use mongodb::{bson::Document, Database};
use std::collections::BTreeMap;

type Rows = BTreeMap<&'static str, Vec<Document>>;

pub(super) async fn snapshot(db: &Database) -> Rows {
    let mut rows = BTreeMap::new();
    for name in [
        "agent_commands",
        "agent_command_orders",
        "model_budget_reservations",
        "agent_log",
    ] {
        let records = db
            .collection::<Document>(name)
            .find(doc! {})
            .sort(doc! {"_id":1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        rows.insert(name, records);
    }
    rows
}

pub(super) async fn record(
    db: &Database,
    harness: &Harness<MongoSandboxStore>,
    assembly: &mut AgentMessageAssembly,
    id: &AgentId,
    generation: u64,
    mode: Cutoff,
    before: &Rows,
) {
    let active = harness
        .store
        .agent_message_snapshot(id)
        .await
        .unwrap()
        .unwrap();
    let (ack, _received) = tokio::sync::mpsc::channel(2);
    let terminal = ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(
            RuntimeOutputSource {
                stream_id: uuid::Uuid::new_v4().to_string(),
                cursor: 1,
                native_conversation_id: active.agent.conversation.conversation_id.clone().unwrap(),
                payload_sha256: "a".repeat(64),
            },
            ack,
        ),
        update: Some(
            Box::new(ConversationUpdate::TurnEnded(PromptResponse::new(
                if mode.finished() {
                    TurnStopReason::EndTurn
                } else {
                    TurnStopReason::Cancelled
                },
            )))
            .into(),
        ),
    };
    let at = layer2_core::now_rfc3339();
    if matches!(mode, Cutoff::Abort) {
        // Reject the final proof write after log, budget, source, control and lane were staged.
        db.run_command(doc! {"collMod":"agent_commands", "validator":{"turn_cancel_outcome":{"$exists":false}}})
            .await.unwrap();
        let failed = harness
            .updates
            .record_output(id, generation, assembly, &terminal, at.clone())
            .await;
        db.run_command(doc! {"collMod":"agent_commands", "validator":{}})
            .await
            .unwrap();
        assert!(
            failed.is_err(),
            "a failed cutoff proof must abort its publication"
        );
        assert_eq!(
            harness
                .store
                .agent_message_snapshot(id)
                .await
                .unwrap()
                .unwrap(),
            active
        );
        assert_eq!(
            &snapshot(db).await,
            before,
            "aborting publication rolls back the complete settlement"
        );
    }
    let admin = db.client().database("admin");
    let configured = if matches!(mode, Cutoff::LostAck) {
        Some(admin.run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":5_i32},
            "data":{"failCommands":["commitTransaction"], "appName":db.client().default_database().unwrap().name(),
                "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"fixture lost commit acknowledgement"}}
        }).await.unwrap())
    } else {
        None
    };
    let result = harness
        .updates
        .record_output(id, generation, assembly, &terminal, at.clone())
        .await;
    if let Some(configured) = configured {
        let cleared = admin
            .run_command(doc! {"configureFailPoint":"failCommand", "mode":"off"})
            .await
            .unwrap();
        let count = |row: &Document| {
            row.get_i64("count")
                .or_else(|_| row.get_i32("count").map(i64::from))
                .unwrap()
        };
        assert!(
            count(&cleared) > count(&configured),
            "lose a real commit acknowledgement"
        );
    }
    assert!(result.unwrap().outcome.turn_closed);
    let settled = snapshot(db).await;
    let published = harness
        .store
        .agent_message_snapshot(id)
        .await
        .unwrap()
        .unwrap();
    // The provider redelivers exactly the same retained frame after losing its acknowledgement.
    let replay = harness
        .updates
        .record_output(
            id,
            generation,
            &mut AgentMessageAssembly::default(),
            &terminal,
            at,
        )
        .await
        .unwrap();
    assert_eq!(
        replay.committed,
        terminal.delivery_receipt().map(|r| r.source.clone())
    );
    assert_eq!(
        harness
            .store
            .agent_message_snapshot(id)
            .await
            .unwrap()
            .unwrap(),
        published
    );
    assert_eq!(
        snapshot(db).await,
        settled,
        "replay preserves the cutoff, both receipts, lane and single budget debit"
    );
}

pub(super) async fn assert_settled(
    db: &Database,
    before: &Rows,
    control: &AdmittedAgentCommand,
    source: &AdmittedAgentCommand,
) {
    let after = snapshot(db).await;
    let row = |collection: &'static str, id: &str| {
        after[collection]
            .iter()
            .find(|row| row.get_str("_id").ok() == Some(id))
            .unwrap()
    };
    let control_row = row(
        "agent_commands",
        control.receipt.envelope.command_id.as_str(),
    );
    let source_row = row(
        "agent_commands",
        source.receipt.envelope.command_id.as_str(),
    );
    let proof = control_row.get_document("turn_cancel_outcome").unwrap();
    let dispatch = control.work.dispatch.as_ref().unwrap();
    assert_eq!(source_row.get_str("status").unwrap(), "interrupted");
    assert_eq!(source_row.get_document("interruption").unwrap(), proof);
    assert_eq!(
        proof.get_i64("op_fence").unwrap(),
        dispatch.claim.fence as i64
    );
    assert_eq!(
        proof.get_i64("turn_sequence").unwrap(),
        dispatch.turn_sequence as i64
    );
    assert_eq!(
        proof.get_i64("runtime_generation").unwrap(),
        dispatch.runtime_generation as i64
    );
    assert_eq!(
        proof.get_str("op_id").unwrap(),
        control_row
            .get_document("turn_cancel")
            .unwrap()
            .get_str("op_key")
            .unwrap()
    );
    assert!(proof.get_i64("event_cursor").unwrap() > dispatch.operation_sequence as i64);
    let AgentOwner::Person { subject } = &source.receipt.envelope.owner else {
        panic!("expected a personal response")
    };
    let owner = format!("owner:{}", subject.as_str());
    let turn = format!(
        "turn:{}:{}",
        dispatch.claim.agent_id.as_str(),
        dispatch.turn_sequence
    );
    let budget = "model_budget_reservations";
    let prior = |id: &str| {
        before[budget]
            .iter()
            .find(|row| row.get_str("_id").ok() == Some(id))
            .unwrap()
            .get_document("record")
            .unwrap()
    };
    let original = prior(&turn).get_document("reservation").unwrap();
    assert!(!original.get_bool("settled").unwrap());
    assert!(row(budget, &turn)
        .get_document("record")
        .unwrap()
        .get_document("reservation")
        .unwrap()
        .get_bool("settled")
        .unwrap());
    let units = original.get_i64("reserved_units").unwrap();
    let account = row(budget, &owner).get_document("record").unwrap();
    assert!(units > 0);
    assert_eq!(
        account.get_i64("reserved").unwrap(),
        prior(&owner).get_i64("reserved").unwrap() - units
    );
    assert_eq!(
        account.get_i64("spent").unwrap(),
        prior(&owner).get_i64("spent").unwrap() + units,
        "exactly one funded Turn debit"
    );
}
