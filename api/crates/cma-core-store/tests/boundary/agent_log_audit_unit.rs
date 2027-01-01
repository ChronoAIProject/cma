use super::retained_decisions::agent;
use cma_core_store::agent_log_segments::{
    audit::{
        persistence::{Batch, MAX_ROWS},
        progress,
        progress_rules::*,
        rules::*,
    },
    incarnation, Head, MAX_ENTRIES, MIGRATION, READER,
};
use cma_core_store::agent_log_storage::{
    fence_prepared_active_head, insert_agent_log_gate, write_active_proof, write_audit_evidence,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::bson::{self, doc, Binary, Bson, Document};
use mongodb::{options::ClientOptions, Client};
use std::time::Duration;

fn captured_agent() -> Agent {
    let mut agent = agent();
    agent.conversation.last_seq = 8;
    agent
}

fn head(agent: &Agent) -> Head {
    Head {
        agent_id: agent.id.to_string(),
        format_version: 1,
        incarnation: incarnation(agent),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 8,
        active_count: 8,
        active_bytes: 80,
        previous_seal: None,
        lifetime_count: 8,
        lifetime_bytes: 80,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 8,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

fn position(head: &Head) -> LogPosition<'_, Head> {
    LogPosition {
        incarnation: &head.incarnation,
        revision: head.revision,
        last: head.last_seq,
        ordinal: head.active_ordinal,
        head,
    }
}

fn checkpoint(ordinal: i64, entries: i64, bytes: i64) -> Document {
    let mut semantic = AgentLogProjectionState::default();
    semantic.through_seq = entries as u64;
    doc! {"next_ordinal":ordinal,"checked_entries":entries,"checked_bytes":bytes,"previous_seal":Bson::Null,
    "semantic":bson::serialize_to_document(&semantic).unwrap()}
}

pub(super) fn stored() -> Document {
    let agent = captured_agent();
    let head = head(&agent);
    doc! {"_id":format!("{}:{}5:audit", agent.id.as_str().len(), agent.id),"format_version":2_i64,
    "agent_id":agent.id.as_str(),"incarnation":&head.incarnation,"audit_id":"audit","holder":"holder",
    "expires_at_ms":0_i64,"fence":1_i64,"step":3_i64,"status":"running","through_seq":8_i64,"head_revision":4_i64,
    "result_generation":"audit-result:fixture","captured_head":bson::serialize_to_document(&head).unwrap(),
    "captured_agent":bson::serialize_to_document(&agent).unwrap(),"completed":checkpoint(0, 0, 0),
    "stage":{"phase":"promoting","generation":"audit-stage:fixture","completed":checkpoint(1, 8, 80),"tail":true,
        "cursor":Bson::Null}}
}

fn read(row: Document) -> Result<Document, SandboxStoreError> {
    progress::read(row, "agt_fixture", "audit")?.document()
}

#[test]
fn an_audit_resumes_only_from_its_exact_progress() {
    assert_eq!(read(stored()).unwrap(), stored());
    let refused = |path: &str, value: Bson| {
        let mut row = stored();
        let (parents, field) = path.rsplit_once('.').unwrap_or(("", path));
        let mut target = &mut row;
        for name in parents.split('.').filter(|name| !name.is_empty()) {
            target = target.get_document_mut(name).unwrap();
        }
        target.insert(field, value);
        assert!(
            matches!(read(row), Err(SandboxStoreError::Corrupt(_))),
            "{path}"
        );
    };
    let long = "g".repeat(161);
    for (path, value) in [
        ("format_version", Bson::Int64(1)),
        ("format_version", Bson::Int32(2)),
        ("audit_id", "other".into()),
        ("incarnation", "other".into()),
        ("through_seq", Bson::Int64(7)),
        ("head_revision", Bson::Int64(3)),
        ("head_revision", Bson::Int32(4)),
        ("fence", Bson::Int64(-1)),
        ("step", Bson::Int64(-1)),
        ("status", "unknown".into()),
        ("status", "complete".into()),
        ("result_generation", "".into()),
        ("result_generation", long.as_str().into()),
        ("result_generation", "generation".into()),
        ("captured_head.active_ordinal", Bson::Int32(0)),
        ("completed.checked_entries", Bson::Int32(0)),
        ("completed.checked_entries", Bson::Int64(9)),
        ("completed.checked_bytes", Bson::Int64(-1)),
        ("completed.next_ordinal", Bson::Int64(2)),
        ("stage.generation", "generation".into()),
        ("stage.generation", "audit-result:fixture".into()),
        ("stage.completed.next_ordinal", Bson::Int64(2)),
        ("stage.completed.checked_entries", Bson::Int64(7)),
        ("stage.completed.checked_bytes", Bson::Int64(81)),
        ("stage.completed.checked_bytes", Bson::Int32(80)),
        ("stage.completed", Bson::Null),
        ("stage.tail", Bson::Boolean(false)),
        ("stage.cursor", "".into()),
        ("stage.cursor", "c".repeat(2_049).into()),
    ] {
        refused(path, value);
    }
    let mut settled = stored();
    settled.insert("status", "complete");
    settled.insert("stage", Bson::Null);
    assert_eq!(read(settled.clone()).unwrap(), settled);
    assert!(progress::read(stored(), "agt_other", "audit").is_err());

    assert!(stage_checkpointed(Some("promoting")));
    assert!(!stage_checkpointed(Some("collecting")) && !stage_checkpointed(None));
    let mut collecting = stored();
    collecting.insert(
        "stage",
        doc! { "phase": "collecting", "generation": "audit-stage:fixture" },
    );
    assert_eq!(read(collecting.clone()).unwrap(), collecting);
    for shared in ["generation", "audit-result:fixture"] {
        collecting.insert(
            "stage",
            doc! { "phase": "collecting", "generation": shared },
        );
        assert!(read(collecting.clone()).is_err(), "{shared}");
    }

    let fields = progress_integer_fields();
    assert!(fields.0.contains(&"head_revision") && fields.1.contains(&"checked_bytes"));
    assert!(matches!(
        audit_status("cancelled"),
        Some(AuditStatus::Cancelled)
    ));
    assert!(audit_status("Running").is_none());
    assert!(audit_request(&"é".repeat(256), &"a".repeat(128)));
    assert!(!audit_request(&"é".repeat(257), "a") && !audit_request("a", &"a".repeat(129)));
    assert!(!audit_request("", "a") && !audit_request("a", ""));

    let claim = |status, expires, cancel, collecting| {
        let stored = StoredClaim {
            status,
            expires,
            fence: 6,
            collecting,
        };
        claim_step(stored, cancel, 100)
    };
    let write = |step| match step {
        ClaimStep::Write(claim) => (
            claim.fence,
            claim.expires,
            claim.keep_stage,
            claim.expired_by,
        ),
        _ => panic!("expected a claim"),
    };
    let running = AuditStatus::Running;
    assert_eq!(
        write(claim(running, 100, false, false)),
        (7, 30_100, true, Some(100))
    );
    assert!(!write(claim(running, 100, false, true)).2);
    assert!(matches!(claim(running, 101, false, false), ClaimStep::Held));
    assert_eq!(write(claim(running, 101, true, false)), (7, 0, false, None));
    assert!(matches!(
        claim(AuditStatus::Corrupt, 0, true, false),
        ClaimStep::Settled
    ));
    let lease = |keep| write_lease(keep, 3, 100).map(|lease| (lease.step, lease.expires));
    assert_eq!(lease(true), Some((4, 30_100)));
    assert_eq!(lease(false), Some((4, 0)));
    assert!(write_lease(false, i64::MAX, 100).is_none());
}

#[test]
fn one_unit_reads_exactly_its_own_rows() {
    assert!(matches!(unit_start(false, true), UnitStart::Settled));
    assert!(matches!(unit_start(true, true), UnitStart::Promote));
    assert!(matches!(unit_start(true, false), UnitStart::Collect));
    assert!(matches!(
        unit_report(UnitResult::SequenceConflict),
        UnitReport::Quarantine
    ));
    assert!(matches!(
        unit_report(UnitResult::Failed),
        UnitReport::Failure
    ));

    let captured = head(&captured_agent());
    let follows = |change: fn(&mut Head)| {
        let mut current = captured.clone();
        change(&mut current);
        snapshot_follows(
            position(&current),
            position(&captured),
            <Head as PartialEq>::eq,
        )
    };
    assert!(follows(|_| {}));
    assert!(follows(|head| {
        head.revision += 1;
        head.last_seq += 1;
        head.active_bytes += 1;
    }));
    assert!(!follows(|head| head.active_bytes += 1));
    assert!(!follows(|head| head.revision -= 1));
    assert!(!follows(|head| {
        head.revision += 1;
        head.incarnation = "other".into();
    }));

    let step = |extra: Option<&u8>, next| match seal_step(extra, next, 4) {
        SealStep::Refuse => "refuse",
        SealStep::Tail => "tail",
        SealStep::Read => "read",
    };
    assert_eq!([3, 4].map(|next| step(None, next)), ["read", "tail"]);
    assert_eq!([3, 4].map(|next| step(Some(&1), next)), ["refuse"; 2]);

    let digest = |byte| {
        Some(Binary {
            subtype: bson::spec::BinarySubtype::Generic,
            bytes: vec![byte; 32],
        })
    };
    let (checked, other) = (digest(1), digest(2));
    let prefix = CheckedPrefix {
        next_ordinal: 1,
        entries: 10,
        bytes: 100,
    };
    let bounds = |ordinal, seal: Option<(i64, i64, i64, &Option<Binary>)>, previous| {
        unit_bounds(
            prefix,
            &checked,
            UnitHead {
                agent: "agent",
                incarnation: "incarnation",
                ordinal,
                first: 11,
                last: 12,
                bytes: 9,
                previous,
            },
            seal.map(|(first, last, total, previous)| UnitSeal {
                agent: "agent",
                incarnation: "incarnation",
                ordinal: 1,
                first,
                last,
                bytes: 50,
                prefix_bytes: total,
                previous,
            }),
            MAX_ENTRIES,
            <Option<Binary> as PartialEq>::eq,
        )
        .map(|unit| (unit.first, unit.last, unit.bytes, unit.tail))
    };
    let limit = 10 + MAX_ENTRIES;
    assert_eq!(bounds(1, None, &checked), Some((11, 12, 9, true)));
    assert_eq!(bounds(1, None, &other), None);
    assert_eq!(bounds(2, None, &checked), None);
    assert_eq!(
        bounds(2, Some((11, limit, 150, &checked)), &other),
        Some((11, limit, 50, false))
    );
    for seal in [
        (11, limit + 1, 150, &checked),
        (12, 20, 150, &checked),
        (11, 9, 150, &checked),
        (11, 20, 151, &checked),
        (11, 20, 150, &other),
        (11, 20, 150, &None),
    ] {
        assert_eq!(bounds(2, Some(seal), &other), None);
    }

    let row = |agent, sequence, creation| UnitRow {
        agent,
        sequence,
        creation,
    };
    assert!(unit_row("agent", row("agent", 1, true), 1, 2));
    assert!(!unit_row("agent", row("agent", 1, false), 1, 2));
    assert!(!unit_row("agent", row("agent", 2, true), 2, 2));
    assert!(!unit_row("agent", row("other", 2, false), 2, 2));
    assert!(!unit_row("agent", row("agent", 3, false), 3, 2));
    assert!(renewal_due(1, 128, 0, 30_000) && !renewal_due(1, 129, 14_999, 30_000));
    assert!(renewal_due(1, 129, 15_000, 30_000));

    let tail = UnitBounds {
        first: 11,
        last: 12,
        bytes: 9,
        tail: true,
    };
    assert!(
        unit_complete(13, 9, tail) && !unit_complete(12, 9, tail) && !unit_complete(13, 8, tail)
    );
    let after = |through, lifetime| {
        unit_checkpoint(prefix, tail, 9, through, lifetime)
            .map(|after| (after.next_ordinal, after.entries, after.bytes))
    };
    assert_eq!(after(12, 109), Some((2, 12, 109)));
    assert_eq!(after(13, 109), None);
    assert_eq!(after(12, 110), None);
}

#[test]
fn evidence_keeps_the_original_facts() {
    let fact = |consumed_by| {
        Some(QueuedFact {
            sequence: 3,
            consumed_by,
        })
    };
    assert!(queued_consumption(3, fact(None), 5));
    assert!(!queued_consumption(3, fact(Some(4)), 5) && !queued_consumption(3, fact(None), 3));
    assert!(!queued_consumption(3, None, 5));
    assert!(
        queued_fact_current(3, true, fact(None)) && queued_fact_current(3, false, fact(Some(4)))
    );
    assert!(
        !queued_fact_current(3, true, fact(Some(4))) && !queued_fact_current(4, true, fact(None))
    );
    let source = |sequence, payload| {
        let row = QueuedSource {
            agent: "agent",
            sequence,
            payload,
        };
        queued_source_matches("agent", 3, "digest", row)
    };
    assert!(source(3, Some("digest")) && !source(4, Some("digest")));
    assert!(!source(3, Some("other")) && !source(3, None));
    let index = |turn, through| index_resumes(5, 9, Some(IndexPosition { turn, through }));
    assert!(index(5, 9) && !index(4, 9) && !index(5, 8) && !index_resumes(5, 9, None));
    assert!(matches!(
        tool_choice(true, ToolRecord::Tool(&7)),
        ToolChoice::Stored(7)
    ));
    assert!(matches!(
        tool_choice::<u8>(true, ToolRecord::Absent),
        ToolChoice::Absent
    ));
    assert!(matches!(
        tool_choice::<u8>(false, ToolRecord::Absent),
        ToolChoice::Uncalled
    ));
    assert!(matches!(
        tool_choice::<u8>(true, ToolRecord::Foreign),
        ToolChoice::Refused
    ));

    let row = |id: String, bytes| doc! {"_id":id,"value":"x".repeat(bytes)};
    let mut rows = Batch::default();
    for number in 0..MAX_ROWS {
        assert!(rows.push(&row(number.to_string(), 1)).unwrap());
    }
    assert!(!rows.push(&row("extra".into(), 1)).unwrap());
    assert!(rows.push(&row("0".into(), 9)).unwrap());
    let mut bytes = Batch::default();
    for number in 0..4 {
        assert!(bytes.push(&row(number.to_string(), 250 * 1024)).unwrap());
    }
    assert!(!bytes.push(&row("next".into(), 250 * 1024)).unwrap());
    assert!(bytes.push(&row("0".into(), 1)).unwrap());
    assert!(bytes.push(&row("next".into(), 250 * 1024)).unwrap());
    assert!(bytes.push(&row("wide".into(), 256 * 1024)).is_err());
    assert!(matches!(batch_push(1, 3, Some(4), 5), BatchPush::Refused));
}

#[test]
fn promotion_and_install_require_the_captured_log() {
    assert!(commit_confirmed::<()>(&CommitResolution::Committed));
    assert!(!commit_confirmed(&CommitResolution::Unknown(())));
    assert!(!commit_confirmed(&CommitResolution::Retry(())));
    assert!(!commit_confirmed(&CommitResolution::Failed(())));
    assert!(matches!(
        promotion_step(false, true),
        PromotionStep::Continue
    ));
    assert!(matches!(
        promotion_step(true, false),
        PromotionStep::Release
    ));
    assert!(matches!(
        promotion_step(true, true),
        PromotionStep::Complete
    ));

    let start = |status, expires, staged| install_start(status, expires, staged);
    assert!(matches!(
        start(AuditStatus::Installed, 1, true),
        InstallStart::Installed
    ));
    assert!(matches!(
        start(AuditStatus::Complete, 0, false),
        InstallStart::Ready
    ));
    for refused in [
        start(AuditStatus::Complete, 1, false),
        start(AuditStatus::Complete, 0, true),
        start(AuditStatus::Running, 0, false),
        start(AuditStatus::Cancelled, 0, false),
    ] {
        assert!(matches!(refused, InstallStart::Refused));
    }

    let agent = captured_agent();
    let head = head(&agent);
    let current = |other_agent: &Agent, other_head: &Head| {
        install_current(
            (other_agent, &agent),
            (other_head, &head),
            <Agent as PartialEq>::eq,
            <Head as PartialEq>::eq,
        )
    };
    assert!(current(&agent, &head));
    let mut renamed = agent.clone();
    renamed.revision += 1;
    let mut rewritten = head.clone();
    rewritten.evidence_generation = "other".into();
    assert!(!current(&renamed, &head) && !current(&agent, &rewritten));

    let prefix = CheckedPrefix {
        next_ordinal: 1,
        entries: 8,
        bytes: 80,
    };
    assert!(install_covers(prefix, 8, 80, 0));
    assert!(!install_covers(prefix, 9, 80, 0) && !install_covers(prefix, 8, 81, 0));
    assert!(!install_covers(prefix, 8, 80, 1));
    assert!(record_fits(StoredRecord::Progress, 1024 * 1024));
    assert!(!record_fits(StoredRecord::Progress, 1024 * 1024 + 1));
    assert!(record_fits(StoredRecord::Projection, 256 * 1024));
    assert!(!record_fits(StoredRecord::Projection, 256 * 1024 + 1));
}

#[tokio::test]
async fn an_unanswered_log_write_is_never_an_acknowledgement() {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(20));
    let database = Client::with_options(options).unwrap().database("cma");
    let mut session = database.client().start_session().await.unwrap();
    let row = || doc! {"_id": "agent"};
    let batch = vec![doc! {"q": row(), "u": row(), "upsert": true}];
    assert!(write_audit_evidence(&database, batch, &mut session)
        .await
        .is_err());
    assert!(write_active_proof(&database, row(), row(), &mut session)
        .await
        .is_err());
    let heads = database.collection("heads");
    assert!(fence_prepared_active_head(&heads, row(), &mut session)
        .await
        .is_err());
    assert!(insert_agent_log_gate(&database, row(), &mut session)
        .await
        .is_err());
}

#[test]
fn both_phases_store_their_generation() {
    use cma_core_store::agent_log_segments::audit::Stage;
    let stage = |row| bson::deserialize_from_document::<Stage>(row).unwrap();
    let collecting = stage(doc! {"phase":"collecting","generation":"audit-stage:first"});
    assert!(matches!(collecting, Stage::Collecting { .. }));
    assert_eq!(collecting.generation(), "audit-stage:first");
    let promoting = stage(stored().get_document("stage").unwrap().clone());
    assert!(matches!(promoting, Stage::Promoting { .. }));
    assert_eq!(promoting.generation(), "audit-stage:fixture");
}
