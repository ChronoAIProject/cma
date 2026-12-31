use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
use crate::store::sandbox_mongo::start_transaction;
use layer2_core::sandbox::store::AgentStore;
use mongodb::{
    bson::{doc, Timestamp},
    options::ReadConcern,
};

const AT: &str = "2026-09-05T00:00:00Z";

async fn reconcile_append_after_unknown(
    store: &MongoSandboxStore,
    expected: &AgentLogEntry,
    at: Timestamp,
) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    append_readback::reconcile_append(store.logs(), expected, at, ScanCaller::UnknownCommitProof)
        .await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn superseded_title_and_suggestion_callbacks_publish_no_companion_event() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::suggestions::{
        work_from_turn, SuggestionCompletion, SuggestionObservation, SuggestionStatus,
        SuggestionStore,
    };
    use layer2_core::sandbox::{
        AgentTitle, AgentTitleClaimRequest, AgentTitleSource, AgentTitleStore,
    };

    for change in ["none", "agent", "parent"] {
        let (client, name, mut store) = database().await;
        let parent = active_sandbox("sbx_callback_fence");
        store.create_sandbox(parent.clone()).await.unwrap();
        let mut agent = ready_agent(&parent, "agt_callback_fence");
        agent.conversation.last_seq = 0;
        // An Agent restart can advance the conversation on the same Sandbox boot.
        agent.conversation.runtime_generation = Some(2);
        store.create_agent(agent.clone()).await.unwrap();
        let mut source = Vec::new();
        for kind in [
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
            },
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: 2,
            },
            AgentLogKind::TurnStarted {
                turn_sequence: 3,
                origin_key: None,
                model: None,
            },
            AgentLogKind::OwnerMessage {
                content: "Explain the design.".into(),
            },
            AgentLogKind::AgentMessage {
                content: "The database records every accepted change.".into(),
            },
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
        ] {
            source.push(
                store
                    .append_agent_log(&agent.id, AT.into(), kind)
                    .await
                    .unwrap(),
            );
        }
        let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
        let request = AgentTitleClaimRequest::new(agent.id.clone(), "fixture-writer");
        let claim = store
            .acquire_agent_title_claim(&request, std::time::SystemTime::now())
            .await
            .unwrap()
            .expect("initial title claim");
        let suggestion =
            work_from_turn(&agent, &parent, &source[2..]).expect("initial suggestion work");
        store
            .suggestions
            .insert_one(crate::store::suggestions::document(&suggestion).unwrap())
            .await
            .unwrap();
        store.writer_policy = std::sync::Arc::new(
            serde_json::from_value(serde_json::json!({
                "mode": "accounts",
                "accounts": [parent.owner.as_str()],
                "capabilities": ["suggested_followup_admission"],
            }))
            .unwrap(),
        );
        let suggestion = store
            .claim_suggestions(suggestion.created_at_ms)
            .await
            .unwrap()
            .expect("the original turn can claim work with independent generations");

        if change == "parent" {
            store
                .sandboxes
                .update_one(
                    doc! { "_id": parent.id.as_str() },
                    doc! { "$set": {
                        "runtime_generation": 2_i64,
                        "record.runtime.provision_generation": 2_i64,
                        "record.lifecycle.runtime_generation_high_water": 2_i64,
                    }},
                )
                .await
                .unwrap();
            let successor = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            assert_eq!(successor.revision, parent.revision);
            assert_eq!(successor.runtime.unwrap().provision_generation, Some(2));
        } else if change == "agent" {
            store
                .agents
                .update_one(
                    doc! { "_id": agent.id.as_str() },
                    doc! { "$set": {
                        "runtime_generation": 3_i64,
                        "record.conversation.runtime_generation": 3_i64,
                    }},
                )
                .await
                .unwrap();
            let successor = store.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(successor.revision, agent.revision);
            assert_eq!(successor.conversation.runtime_generation, Some(3));
        }

        let title_published = store
            .complete_agent_title(
                &claim,
                &AgentTitle::new("Design notes").unwrap(),
                AgentTitleSource::Generated,
                AT.into(),
            )
            .await
            .unwrap();
        assert_eq!(title_published, change == "none");
        store
            .complete_suggestions(
                &suggestion,
                SuggestionCompletion {
                    status: SuggestionStatus::Empty,
                    set: None,
                    observation: SuggestionObservation {
                        elapsed_ms: 1,
                        usage: Default::default(),
                        failure: None,
                    },
                },
            )
            .await
            .unwrap();
        let title = store.agent_title(&agent.id).await.unwrap();
        let logs = store.agent_log(&agent.id, 0, 100).await.unwrap();
        assert_eq!(title.is_some(), change == "none");
        assert_eq!(&logs[..source.len()], source);
        if change == "none" {
            assert!(
                matches!(&logs[source.len()..], [entry] if matches!(entry.kind, AgentLogKind::TitleSet { .. }))
            );
        } else {
            assert_eq!(logs.len(), source.len());
        }
        let row = store
            .suggestions
            .find_one(doc! { "_id": &suggestion.id })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.get_str("status").unwrap(),
            if change == "none" { "empty" } else { "expired" }
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn single_append_receipt_refuses_absent_mismatched_and_uncommitted_rows() {
    for enabled in [false, true] {
        let client =
            mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
                .await
                .unwrap();
        let name = format!("cma_receipt_negative_{}", uuid::Uuid::new_v4().simple());
        let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let mut agent = ready_agent(&active_sandbox("sbx_receipt"), "agt_receipt");
        agent.conversation.last_seq = 0;
        agent.conversation.conversation_id = None;
        agent.conversation.runtime_generation = None;
        store.create_agent(agent.clone()).await.unwrap();
        let created = store
            .append_agent_log(
                &agent.id,
                AT.into(),
                AgentLogKind::Created {
                    workspace_id: agent.workspace_id.clone(),
                    worktree_id: agent.creation_worktree_id().clone(),
                },
            )
            .await
            .unwrap();
        if enabled {
            store = store
                .prepare_bounded_admission(std::slice::from_ref(&agent.id))
                .await
                .unwrap();
        }
        let mut observed = client.start_session().snapshot(true).await.unwrap();
        store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut observed)
            .await
            .unwrap();
        let at = observed.snapshot_time().unwrap();
        let expected = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: 2,
            appended_at: AT.into(),
            kind: AgentLogKind::ModeChanged {
                mode: "code".into(),
            },
        };
        let mut absent_agent = expected.clone();
        absent_agent.agent_id = AgentId("agt_absent_receipt".into());
        for absent in [&absent_agent, &expected] {
            assert!(reconcile_append_after_unknown(&store, absent, at)
                .await
                .unwrap()
                .is_none());
        }
        let mut mismatch = created.clone();
        mismatch.appended_at = "2026-09-05T00:00:01Z".into();
        assert!(matches!(
            reconcile_append_after_unknown(&store, &mismatch, at).await,
            Err(SandboxStoreError::SequenceConflict)
        ));
        // The real append transaction has written the row and summary, but
        // neither an older pinned snapshot nor an aborted write is a receipt.
        let mut writing = client.start_session().await.unwrap();
        start_transaction(&mut writing).await.unwrap();
        let pending = append_in_transaction(
            &store,
            &mut writing,
            &agent.id,
            AT.into(),
            expected.kind.clone(),
        )
        .await
        .unwrap_or_else(|_| panic!("append transaction must prepare successfully"));
        assert_eq!(pending, expected);
        assert!(reconcile_append_after_unknown(&store, &expected, at)
            .await
            .unwrap()
            .is_none());
        writing.abort_transaction().await.unwrap();
        let mut after_abort = client.start_session().snapshot(true).await.unwrap();
        store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut after_abort)
            .await
            .unwrap();
        assert!(reconcile_append_after_unknown(
            &store,
            &expected,
            after_abort.snapshot_time().unwrap(),
        )
        .await
        .unwrap()
        .is_none());
        assert_eq!(
            store
                .agent_log
                .count_documents(doc! { "agent_id": agent.id.as_str() })
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .get_agent(&agent.id)
                .await
                .unwrap()
                .unwrap()
                .conversation
                .last_seq,
            1
        );
        assert_eq!(
            reconcile_append_after_unknown(&store, &created, at)
                .await
                .unwrap(),
            Some(created)
        );
        client.database(&name).drop().await.unwrap();
    }
}
