use cma_core_store::agent_log_codec::read_entry;
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogKind, AgentPreparationStage};
use mongodb::bson::{self, doc, Document};

fn historical_row(kind: Document) -> Document {
    doc! {
        "_id": "agt_history:00000000000000000007",
        "document_schema_version": 1_i64,
        "agent_id": "agt_history",
        "seq": 7_i64,
        "record": {
            "agent_id": "agt_history",
            "seq": 7_i64,
            "appended_at": "2026-09-05T00:00:01Z",
            "kind": kind,
        },
    }
}

#[test]
fn retained_work_step_tags_keep_the_old_decode_order() {
    let completed = doc! { "type": "work_step_completed", "step": "publish_ready" };
    let decoded = read_entry(&historical_row(completed.clone())).unwrap();
    assert_eq!(decoded.kind.initial_preparation_failure(), None);
    assert_eq!(
        bson::serialize_to_document(&decoded.kind).unwrap(),
        completed
    );

    let current = historical_row(doc! { "type": "deleted" });
    assert!(matches!(
        read_entry(&current).unwrap().kind,
        AgentLogKind::Deleted
    ));

    let mut malformed = historical_row(doc! { "type": "work_step_failed", "step": "unknown" });
    malformed.insert("seq", 8_i64);
    match read_entry(&malformed) {
        Err(SandboxStoreError::Corrupt(detail)) => assert!(detail.contains("unknown")),
        other => panic!("expected the retained decoder's invalid action error, got {other:?}"),
    }
}

#[test]
fn retained_failure_keeps_its_exact_stage_and_original_payload() {
    use AgentPreparationStage::*;

    for (step, stage) in [
        ("wait_for_workspace", Some(WaitForWorkspace)),
        ("add_worktree", Some(AddWorktree)),
        ("materialize_home", Some(MaterializeHome)),
        ("install_skill", Some(InstallSkill)),
        ("open_conversation", Some(OpenConversation)),
        ("publish_ready", Some(PublishReady)),
        ("publish_connection", None),
        ("remove_home", None),
    ] {
        let payload = doc! {
            "type": "work_step_failed",
            "step": step,
            "failure": {"class": "fixture", "detail": "retained failure"},
        };
        let decoded = read_entry(&historical_row(payload.clone())).unwrap();
        let failure = decoded.kind.initial_preparation_failure();
        assert_eq!(failure.map(|(stage, _)| stage), stage);
        if let Some((_, failure)) = failure {
            assert_eq!(failure.class, "fixture");
            assert_eq!(failure.detail, "retained failure");
        }
        assert_eq!(bson::serialize_to_document(&decoded.kind).unwrap(), payload);
    }
}
