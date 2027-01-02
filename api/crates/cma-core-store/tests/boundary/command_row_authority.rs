use cma_core_store::agent_commands::{command_row_rules::*, records};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::agent_io::{
        AdmissionReceipt, AdmittedAgentCommand, AgentActor, AgentAuthorizationRevision,
        AgentCommand, AgentCommandEnvelope, AgentCommandPolicy as _, AgentCommandSource,
        AgentOwner, AgentResponseStatus, AgentSourceKind, CommandFailureCode, CommandLedgerError,
        QueuedInputRevision, AGENT_IO_SCHEMA_VERSION,
    },
    AgentId, SubjectId,
};
use mongodb::bson::{doc, Bson};

const ADMITTED_AT: &str = "2026-01-01T00:00:00Z";
const DEADLINE: &str = "2026-01-01T00:02:00Z";

pub(super) fn command() -> AdmittedAgentCommand {
    let command = AgentCommand::message("Original fixture input.");
    AdmittedAgentCommand {
        queued_input: None,
        receipt: AdmissionReceipt {
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: AgentCommandId("command-1".into()),
                agent_id: AgentId("agt_fixture".into()),
                owner: AgentOwner::Person {
                    subject: SubjectId::new("owner"),
                },
                actor: AgentActor::Human {
                    subject: SubjectId::new("owner"),
                },
                source: AgentCommandSource {
                    kind: AgentSourceKind::UserInterface,
                    reference: "test".into(),
                },
                correlation_id: "fixture".into(),
                request_fingerprint: command.fingerprint().unwrap(),
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "personal-owner".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
                command,
            },
            response_id: Some(AgentResponseId("response-1".into())),
            admitted_at: ADMITTED_AT.into(),
            agent_order: 7,
            event_cursor: 11,
        },
        key_sha256: "c".repeat(64),
        queue_deadline: DEADLINE.into(),
        status: AgentResponseStatus::Queued,
        revision: 1,
        target_turn: None,
        work: Default::default(),
    }
}

#[test]
fn command_bson_integers_keep_width_and_optional_presence() {
    assert_eq!(records::integer(&Bson::Int32(-17)), Some(-17_i64));
    assert_eq!(records::integer(&Bson::Int64(i64::MAX)), Some(i64::MAX));
    assert_eq!(records::integer(&Bson::Double(7.0)), None);
    assert_eq!(records::integer(&Bson::Null), None);
    assert_eq!(command_optional_unsigned(None), Some(None));
    assert_eq!(command_optional_unsigned(Some(None)), None);
    assert_eq!(command_optional_unsigned(Some(Some(9))), Some(Some(9)));
}

#[test]
fn command_status_requires_matching_mirrors_and_preserves_write_order() {
    assert_eq!(
        records::dispatched_status_filter(),
        doc! {"$in":["running","in_progress","waiting_action"]}
    );
    assert_eq!(
        records::work_scan_status_filter(),
        doc! {"$in":["queued","running","in_progress","waiting_action"]}
    );
    assert_eq!(
        records::claimable_status_filter(),
        doc! {"$in":["queued","waiting_action"]}
    );

    let record = command();
    for alternative in ["admitted", "pending_startup"] {
        let mut row = records::document(&record).unwrap();
        records::set_status(&mut row, alternative).unwrap();
        assert_eq!(row.get_str("status").unwrap(), alternative);
        assert_eq!(
            row.get_document("record")
                .unwrap()
                .get_str("status")
                .unwrap(),
            alternative
        );
        assert_eq!(records::read(&row).unwrap(), record);
        row.insert("status", "queued");
        assert_eq!(records::read(&row), Err(CommandLedgerError::Corrupt));
    }
    assert_eq!(
        command_status_projection("running", Some("running")),
        Some("in_progress")
    );
    assert_eq!(
        command_status_projection("interrupted", Some("interrupted")),
        Some("cancelled")
    );
    assert_eq!(
        command_status_projection("running", Some("in_progress")),
        None
    );

    let mut malformed = doc! {"status":"queued", "record": Bson::Null};
    assert_eq!(
        records::set_status(&mut malformed, "running"),
        Err(CommandLedgerError::Corrupt)
    );
    assert_eq!(malformed, doc! {"status":"running","record":Bson::Null});
}

#[test]
fn command_interruption_requires_the_positive_fence_and_original_cursor() {
    let mut original = command();
    original.status = AgentResponseStatus::Cancelled;
    let mut row = records::document(&original).unwrap();
    records::set_status(&mut row, "interrupted").unwrap();
    let expected = doc! {"op_fence":1_i64,"event_cursor":11_i64,"at":ADMITTED_AT};
    row.insert("interruption", &expected);
    assert_eq!(records::read(&row).unwrap(), original);
    for (field, bad) in [
        ("op_fence", Bson::Int32(1)),
        ("op_fence", Bson::Int64(0)),
        ("event_cursor", Bson::Int64(10)),
        ("event_cursor", Bson::Int64(-1)),
        ("at", Bson::String("unknown".into())),
    ] {
        let mut interruption = expected.clone();
        interruption.insert(field, bad);
        row.insert("interruption", interruption);
        assert_eq!(records::read(&row), Err(CommandLedgerError::Corrupt));
    }
    assert!(!command_interruption_matches(
        Some(1),
        Some(i64::MAX),
        u64::MAX,
        true,
        false
    ));
    assert!(!command_interruption_matches(
        Some(1),
        Some(11),
        11,
        true,
        true
    ));
}

#[test]
fn queued_command_input_requires_the_exact_int32_marker_and_retained_text() {
    let mut record = command();
    record.revision = 2;
    record.queued_input = Some(QueuedInputRevision {
        schema_version: 1,
        command_id: AgentCommandId("command-1".into()),
        command_revision: 2,
        text: "Retained fixture update.".into(),
    });
    let row = records::document(&record).unwrap();
    assert_eq!(
        row.get_document("record")
            .unwrap()
            .get("queued_input_required"),
        Some(&Bson::Int32(1))
    );
    assert_eq!(
        records::read(&row).unwrap().effective_command().unwrap(),
        AgentCommand::message("Retained fixture update.")
    );
    for wrong in [
        None,
        Some(Bson::Null),
        Some(Bson::Int64(1)),
        Some(Bson::Int32(2)),
    ] {
        let mut malformed = row.clone();
        let nested = malformed.get_document_mut("record").unwrap();
        if let Some(wrong) = wrong {
            nested.insert("queued_input_required", wrong);
        } else {
            nested.remove("queued_input_required");
        }
        assert_eq!(records::read(&malformed), Err(CommandLedgerError::Corrupt));
    }
    let mut missing_input = row;
    missing_input.remove("queued_input");
    assert_eq!(
        records::read(&missing_input),
        Err(CommandLedgerError::Corrupt)
    );
}

#[test]
fn command_failure_sidecars_keep_legacy_storage_and_refuse_conflicts() {
    for (failure, sidecar, label) in [
        (
            CommandFailureCode::OwnerBudgetExhausted,
            "model_budget_failure",
            "owner_exhausted",
        ),
        (
            CommandFailureCode::SessionCapacityUnavailable,
            "admission_capacity_failure",
            "session_capacity_unavailable",
        ),
    ] {
        let mut record = command();
        record
            .reject_unclaimed(record.revision, failure, ADMITTED_AT.into())
            .unwrap();
        let row = records::document(&record).unwrap();
        assert_eq!(row.get_str(sidecar).unwrap(), label);
        assert_eq!(
            row.get_document("record")
                .unwrap()
                .get_document("work")
                .unwrap()
                .get_document("failure")
                .unwrap()
                .get_str("code")
                .unwrap(),
            "execution_failed"
        );
        assert_eq!(records::read(&row).unwrap(), record);
        let mut conflicting = row.clone();
        conflicting.insert("model_budget_failure", "owner_exhausted");
        conflicting.insert("admission_capacity_failure", "session_capacity_unavailable");
        assert_eq!(
            records::read(&conflicting),
            Err(CommandLedgerError::Corrupt)
        );
        let mut malformed = row;
        malformed.insert(sidecar, Bson::Null);
        assert_eq!(records::read(&malformed), Err(CommandLedgerError::Corrupt));
    }
}

#[test]
fn command_readback_refuses_changed_mirrors_and_unexpected_external_event() {
    let record = command();
    let row = records::document(&record).unwrap();
    assert_eq!(records::read(&row).unwrap(), record);
    for (field, value) in [
        ("_id", Bson::String("foreign-command".into())),
        ("agent_id", Bson::String("foreign-agent".into())),
        ("revision", Bson::Int32(1)),
        ("external_event_key", Bson::String("foreign-event".into())),
    ] {
        let mut wrong = row.clone();
        wrong.insert(field, value);
        assert_eq!(records::read(&wrong), Err(CommandLedgerError::Corrupt));
    }
    assert_eq!(command_mirror("record"), CommandMirror::Aggregate);
    assert_eq!(command_mirror("status"), CommandMirror::NormalizedStatus);
    assert_eq!(command_mirror("revision"), CommandMirror::Exact);
    let (five, six) = (Bson::Int32(5), Bson::Int32(6));
    let field = |name, text, stored| MirroredField {
        name,
        expected: &five,
        text,
        stored,
    };
    let agree = |event, last| {
        let fields = [
            field("record", None, Some(&six)),
            field("status", Some("queued"), Some(&six)),
            field("revision", None, last),
        ];
        command_mirrors_agree((Some(&five), event), &fields, "queued", |left, right| {
            left == right
        })
    };
    assert!(agree(Some(&five), Some(&five)));
    for (event, last) in [
        (None, Some(&five)),
        (Some(&six), Some(&five)),
        (Some(&five), Some(&six)),
        (Some(&five), None),
    ] {
        assert!(!agree(event, last));
    }
    assert!(command_status_mirror_matches(Some("queued"), "queued"));
    assert!(!command_status_mirror_matches(
        Some("running"),
        "in_progress"
    ));
    assert!(command_exact_mirror_matches::<Bson, _>(
        None,
        None,
        |left, right| left == right
    ));
    assert!(!command_exact_mirror_matches(
        Some(&Bson::Int32(1)),
        Some(&Bson::Int64(1)),
        |left, right| left == right
    ));
}

#[test]
fn reconcile_head_authority_requires_the_exact_nonempty_agent_and_sandbox() {
    assert_eq!(reconcile_agent_id("agt_one"), Some("agt_one"));
    assert_eq!(reconcile_agent_id(""), None);
    let shard = |id| {
        assert_eq!(id, "sandbox-a");
        19
    };
    assert_eq!(
        reconcile_sandbox_identity(Some("sandbox-a"), Some("sandbox-a"), Some(19), shard),
        Some("sandbox-a")
    );
    assert_eq!(
        reconcile_sandbox_identity(Some("sandbox-a"), Some("sandbox-b"), Some(19), |_| panic!(
            "foreign parent"
        )),
        None
    );
    assert_eq!(
        reconcile_sandbox_identity(Some("sandbox-a"), Some("sandbox-a"), Some(20), shard),
        None
    );
    assert_eq!(
        reconcile_sandbox_identity(Some(""), Some(""), Some(19), |_| panic!("empty parent")),
        None
    );

    assert!(reconcile_working_without_approval(
        true,
        ReconcileApprovalPolicy::Absent
    ));
    assert!(reconcile_working_without_approval(
        true,
        ReconcileApprovalPolicy::Policy {
            approval_present: false
        }
    ));
    assert!(!reconcile_working_without_approval(
        true,
        ReconcileApprovalPolicy::Policy {
            approval_present: true
        }
    ));
    assert!(!reconcile_working_without_approval(
        true,
        ReconcileApprovalPolicy::Malformed
    ));
    assert!(!reconcile_working_without_approval(
        false,
        ReconcileApprovalPolicy::Absent
    ));
}

#[tokio::test]
async fn ledger_updates_name_their_row_and_revision() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let store = cma_core_store::CoreStore::new(client.database("ledger_fixture"));
    let command = command();
    let update = store.command_row_update(&command, 4).unwrap();
    assert_eq!(
        update.filter,
        doc! { "_id": "command-1", "channel_history_seal": {"$exists": false}, "revision": 4_i64 }
    );
    let mongodb::options::UpdateModifications::Document(change) = update.update else {
        panic!("a command update is one document");
    };
    let fields = change.get_document("$set").unwrap();
    assert!(!fields.contains_key("_id"));
    let mut stored = records::document(&command).unwrap();
    stored.remove("_id");
    assert_eq!(fields, &stored);
    assert!(store.command_row_update(&command, u64::MAX).is_err());

    let lane = store
        .command_lane_update(&command, &Default::default())
        .unwrap();
    assert_eq!(lane.filter, doc! { "_id": "agt_fixture" });
    assert_eq!(lane.upsert, None);
}

#[tokio::test]
async fn a_command_read_returns_the_driver_error() {
    let client = mongodb::Client::with_uri_str(
        "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50",
    )
    .await
    .unwrap();
    let store = cma_core_store::CoreStore::new(client.database("ledger_fixture"));
    let command = command();
    let envelope = &command.receipt.envelope;
    let response = command.receipt.response_id.as_ref().unwrap();
    for result in [
        store.admitted_command_row("scope", "key").await,
        store.external_event_command_row("event").await,
        store.response_command_row(response).await,
        store.command_row(&envelope.command_id).await,
    ] {
        let error = result.unwrap_err();
        assert!(
            matches!(
                *error.kind,
                mongodb::error::ErrorKind::ServerSelection { .. }
            ),
            "{error}"
        );
    }
}
