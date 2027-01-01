use cma_core_store::agent_log_codec::{historical::HistoricalStep, read_entry, StoredAction};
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

#[test]
fn every_stored_action_names_its_own_step() {
    type Named = fn(&HistoricalStep) -> bool;
    let steps: [(&str, Named); 18] = [
        ("wait_for_workspace", |step| {
            matches!(step, HistoricalStep::WaitForWorkspace)
        }),
        ("add_worktree", |step| {
            matches!(step, HistoricalStep::AddWorktree)
        }),
        ("materialize_home", |step| {
            matches!(step, HistoricalStep::MaterializeHome)
        }),
        ("install_skill", |step| {
            matches!(step, HistoricalStep::InstallSkill)
        }),
        ("open_conversation", |step| {
            matches!(step, HistoricalStep::OpenConversation)
        }),
        ("publish_ready", |step| {
            matches!(step, HistoricalStep::PublishReady)
        }),
        ("publish_connection", |step| {
            matches!(step, HistoricalStep::PublishConnection)
        }),
        ("dispatch_first_message", |step| {
            matches!(step, HistoricalStep::DispatchFirstMessage)
        }),
        ("fence_interaction", |step| {
            matches!(step, HistoricalStep::FenceInteraction)
        }),
        ("close_process", |step| {
            matches!(step, HistoricalStep::CloseProcess)
        }),
        ("publish_stopped", |step| {
            matches!(step, HistoricalStep::PublishStopped)
        }),
        ("ensure_process_closed", |step| {
            matches!(step, HistoricalStep::EnsureProcessClosed)
        }),
        ("remove_home", |step| {
            matches!(step, HistoricalStep::RemoveHome)
        }),
        ("remove_worktree", |step| {
            matches!(step, HistoricalStep::RemoveWorktree)
        }),
        ("publish_deleted", |step| {
            matches!(step, HistoricalStep::PublishDeleted)
        }),
        ("restart_conversation", |step| {
            matches!(step, HistoricalStep::RestartConversation)
        }),
        ("restart_teardown", |step| {
            matches!(step, HistoricalStep::RestartTeardown)
        }),
        ("none", |step| matches!(step, HistoricalStep::None)),
    ];
    for (at, (stored, _)) in steps.iter().enumerate() {
        let action: StoredAction = bson::deserialize_from_bson((*stored).into()).unwrap();
        let step = action.step();
        for (other, (name, is_step)) in steps.iter().enumerate() {
            assert_eq!(is_step(&step), at == other, "{stored} against {name}");
        }
    }
    for unknown in ["WaitForWorkspace", "prepare_workspace", ""] {
        assert!(bson::deserialize_from_bson::<StoredAction>(unknown.into()).is_err());
    }
}
