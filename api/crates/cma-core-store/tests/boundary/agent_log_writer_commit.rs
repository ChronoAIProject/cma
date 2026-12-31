use super::{
    agent_log_capture::Scope,
    agent_log_legacy_proof::{agent_at, UnansweredStore},
};
use cma_core_store::{
    agent_log_segments::{
        capture_point_context::PointFormat,
        digest,
        publication::PublicationIdentity,
        writer_bootstrap::{rules::*, staging::batch_error},
        writer_commit::{
            certify_turn, envelope_fields, fields::*, output::*, output_rules::*, publish_existing,
            rules::*, AggregateUpdate, PublicationInput, PublicationStore,
        },
        writer_plan::{AppendCapacity, RolloverPermission, SourceFormat},
        writer_transactions::{
            rules::{commit_result, CommitResult},
            WriterTransactions,
        },
        TransactionLogError, FORMAT,
    },
    agent_log_storage::{publication_admission::rules::AdmissionKind, QUARANTINE_FIELD},
};
use cma_kit_mongo::transactions::CommitResolution;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogProjectionState, AgentLogTurnFacts, AgentStatus,
    ConversationState,
};
use mongodb::{
    bson::{self, doc, Bson, Document},
    error::Error,
    ClientSession,
};

/// Transactions of a database that never answers.
pub(super) struct Unstarted;

impl WriterTransactions for Unstarted {
    fn begin(_: &mut ClientSession) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Err(Error::custom("not started")) })
    }
    fn commit(_: &mut ClientSession) -> BoxFuture<'_, CommitResolution<Error>> {
        Box::pin(async { unreachable!("nothing was started") })
    }
    fn abort(_: &mut ClientSession) -> BoxFuture<'_, ()> {
        Box::pin(async { unreachable!("nothing was started") })
    }
}

impl PublicationStore for UnansweredStore {
    type Transactions = Unstarted;

    fn replacement_fields(agent: &Agent) -> Result<Document, SandboxStoreError> {
        Ok(doc! { "revision": agent.revision as i64 })
    }
}

const TIME: &str = "2026-12-31T00:00:00Z";

fn lineage(agent: &Agent) -> Lineage<'_> {
    Lineage {
        id: agent.id.as_str(),
        incarnation: "incarnation",
        fingerprint: &agent.creation_fingerprint,
        worktree: agent.creation_worktree_id().as_str(),
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
    }
}

#[test]
fn a_publication_continues_only_the_captured_agent() {
    let agent = agent_at(4);
    let changed = agent_at(5);
    let same = <Agent as PartialEq>::eq;
    let at = |revision, last| AgentPosition { revision, last };
    let captured = |projected| CapturedBasis {
        incarnation: "incarnation",
        projected,
        generations: (3, 2),
    };
    let continues = |stored: &Agent, next: &Lineage<'_>, after, projected, times: &[&str]| {
        publication_continues(
            (&agent, stored),
            same,
            &lineage(&agent),
            next,
            (at(7, 4), after),
            &captured(projected),
            times,
            TIME,
        )
    };
    let own = lineage(&agent);
    let rows = [TIME, TIME];
    assert!(continues(&agent, &own, at(8, 6), (3, 2), &rows));
    assert!(continues(&agent, &own, at(7, 4), (3, 2), &[]));
    assert!(!continues(&changed, &own, at(8, 6), (3, 2), &rows));
    assert!(!continues(&agent, &own, at(8, 7), (3, 2), &rows));
    assert!(!continues(&agent, &own, at(6, 6), (3, 2), &rows));
    assert!(!continues(&agent, &own, at(8, 6), (4, 2), &rows));
    assert!(!continues(&agent, &own, at(8, 6), (3, 1), &rows));
    let later = [TIME, "2026-12-31T00:00:01Z"];
    assert!(!continues(&agent, &own, at(8, 6), (3, 2), &later));
    for change in 0..7 {
        let mut next = lineage(&agent);
        *[
            &mut next.id,
            &mut next.incarnation,
            &mut next.fingerprint,
            &mut next.worktree,
            &mut next.owner,
            &mut next.sandbox,
            &mut next.workspace,
        ][change] = "other";
        assert!(!same_lineage(&own, &next));
        assert!(!continues(&agent, &next, at(8, 6), (3, 2), &rows));
    }
}

/// Its Agent row never arrives, so no source is captured and nothing is written.
#[tokio::test]
async fn an_unread_source_is_never_published() {
    let store = UnansweredStore::new(true).await;
    let agent = agent_at(4);
    let mut scope = Scope::without_row(&store).await;
    let operation = PublicationIdentity {
        key: "fixture-publication".into(),
        fingerprint: digest::binary(vec![3; 32]),
        appended_at: TIME.into(),
    };
    let input = PublicationInput {
        operation: &operation,
        current: &agent,
        next: &agent,
        logs: &[],
        capacity: AppendCapacity::Normal,
        result_digest: digest::binary(vec![5; 32]),
    };
    let update = AggregateUpdate {
        filter: doc! {},
        fields: UnansweredStore::replacement_fields(&agent).unwrap(),
    };
    let published = publish_existing(&store, &mut scope, input, update).await;
    assert!(matches!(
        published.err().unwrap(),
        TransactionLogError::Domain(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn only_a_stored_admission_gives_a_permission() {
    let row = doc! { "_id": "admission" };
    let other = doc! { "_id": "other" };
    let same = <Document as PartialEq>::eq;
    assert!(stored_exactly(Some(&row), &row, same));
    assert!(!stored_exactly(Some(&other), &row, same));
    assert!(!stored_exactly(None, &row, same));

    use PointFormat::{Legacy, Segmented};
    assert_eq!(publication_source(Legacy), SourceFormat::Legacy);
    assert_eq!(publication_source(Segmented), SourceFormat::Segmented);
    assert!(adoption_fits(Legacy, Some(&())) && !adoption_fits::<()>(Legacy, None));
    assert!(adoption_fits::<()>(Segmented, None) && !adoption_fits(Segmented, Some(&())));
    assert!(asks_rollover::<()>(None, AppendCapacity::Normal));
    assert!(!asks_rollover::<()>(None, AppendCapacity::Delete));
    assert!(!asks_rollover::<()>(None, AppendCapacity::StopOrFailure));
    assert!(!asks_rollover(Some(&()), AppendCapacity::Normal));

    let agent = agent_at(4);
    let mut opened = agent.conversation.clone();
    opened.last_seq += 1;
    let (failed, ready) = (AgentStatus::Failed.name(), AgentStatus::Ready.name());
    let change = |entries, next, worktree, status| RecoveryChange {
        entries,
        conversation: (&agent.conversation, next),
        worktree: ("worktree", worktree),
        status: (status, ready),
    };
    let kept = change(0, &agent.conversation, "worktree", failed);
    let changed = [
        change(1, &agent.conversation, "worktree", failed),
        change(0, &opened, "worktree", failed),
        change(0, &agent.conversation, "other", failed),
        change(0, &agent.conversation, "worktree", ready),
    ];
    let route = |source, staged: Option<&()>, admission, change: &RecoveryChange<'_, _>| {
        let same = <ConversationState as PartialEq>::eq;
        publication_route(source, staged, admission, change, same)
    };
    use AdmissionKind::{Activation, CapacityRecovery, Rollover};
    use PublicationRoute::{Adopt, Closed, Conflict, Continue, RecoveryChanged};
    use RolloverPermission as Permission;
    let staged = Some(&());
    for (admission, with, without) in [
        (None, Closed, Closed),
        (Some(Rollover), Conflict, Conflict),
        (Some(Activation), Adopt(Permission::Normal), Closed),
        (
            Some(CapacityRecovery),
            Adopt(Permission::LegacyRecovery),
            Closed,
        ),
    ] {
        assert_eq!(route(SourceFormat::Legacy, staged, admission, &kept), with);
        assert_eq!(route(SourceFormat::Legacy, None, admission, &kept), without);
    }
    for (admission, expected) in [
        (None, Continue(Permission::Closed)),
        (Some(Rollover), Continue(Permission::Normal)),
        (Some(Activation), Conflict),
        (
            Some(CapacityRecovery),
            Continue(Permission::SegmentedRecovery),
        ),
    ] {
        assert_eq!(
            route(SourceFormat::Segmented, None, admission, &kept),
            expected
        );
        assert_eq!(
            route(SourceFormat::Segmented, staged, admission, &kept),
            Conflict
        );
    }
    for change in &changed {
        let recovery = Some(CapacityRecovery);
        assert_eq!(
            route(SourceFormat::Legacy, None, recovery, change),
            RecoveryChanged
        );
        assert_eq!(
            route(SourceFormat::Legacy, staged, recovery, change),
            RecoveryChanged
        );
        assert_eq!(
            route(SourceFormat::Segmented, None, recovery, change),
            RecoveryChanged
        );
        assert_eq!(
            route(SourceFormat::Segmented, None, None, change),
            Continue(Permission::Closed)
        );
    }
}

#[test]
fn stored_evidence_repeats_the_captured_facts() {
    assert!(has_stored_source(9, 9) && !has_stored_source(10, 9));
    let stored = |sequence, consumed| Some(QueuedSource { sequence, consumed });
    assert!(queued_source_open(4, stored(4, None)));
    assert!(!queued_source_open(4, stored(4, Some(6))));
    assert!(!queued_source_open(4, stored(5, None)) && !queued_source_open(4, None));
    assert_eq!(turn_source(4, Some(4), Some(4)), Some(TurnSource::Active));
    assert_eq!(
        turn_source(2, Some(4), Some(2)),
        Some(TurnSource::Completed)
    );
    assert_eq!(turn_source(9, Some(4), None), None);

    let same = <Document as PartialEq>::eq;
    let (facts, other) = (doc! { "turn": 4_i64 }, doc! { "turn": 5_i64 });
    let current = |captured, stored, sequence, last| {
        turn_evidence_current(captured, stored, sequence, last, same)
    };
    use StoredTurn::{Absent, Other, Turn};
    assert!(current(Some(&facts), Turn(&facts), 4, 9));
    assert!(!current(Some(&facts), Turn(&other), 4, 9));
    assert!(!current(Some(&facts), Absent, 10, 9) && !current(Some(&facts), Other, 4, 9));
    assert!(current(None, Absent, 10, 9) && !current(None, Absent, 9, 9));
    assert!(!current(None, Turn(&facts), 10, 9) && !current(None, Other, 10, 9));
    assert!(!current(None, Absent, 10, -1));
}

#[test]
fn a_turn_row_repeats_its_captured_facts() {
    use cma_core_store::agent_log_segments::evidence::EvidenceRecord;
    assert!(is_turn_row("turn"));
    for kind in ["turn_output", "tool_output", "message", "Turn", ""] {
        assert!(!is_turn_row(kind), "{kind}");
    }
    let facts = super::agent_log_transcript_points::facts();
    let sequence = facts.turn_sequence;
    let (key, new) = (sequence.to_string(), (sequence + 100).to_string());
    let last = sequence as i64 + 99;
    let turn = |facts: &AgentLogTurnFacts| EvidenceRecord::Turn {
        facts: Box::new(facts.clone()),
    };
    let mut later = facts.clone();
    later.started_at.push('9');
    let mut captured = AgentLogProjectionState::default();
    captured.active = Some(facts.clone());
    let certified =
        |state: &AgentLogProjectionState, key: &str, record: Option<&EvidenceRecord>| {
            match certify_turn(state, key, record, last) {
                Ok(()) => true,
                Err(SandboxStoreError::Corrupt(_)) => false,
                Err(other) => panic!("{other:?}"),
            }
        };
    assert!(certified(&captured, &key, Some(&turn(&facts))));
    // The captured turn is stored with other facts, or is not stored at all.
    assert!(!certified(&captured, &key, Some(&turn(&later))));
    assert!(!certified(&captured, &key, None));
    for record in super::agent_log_event_views::every_record() {
        if !matches!(record, EvidenceRecord::Turn { .. }) {
            assert!(!certified(&captured, &key, Some(&record)), "{record:?}");
        }
    }
    // Only a turn after the captured log is new.
    assert!(certified(&captured, &new, None));
    assert!(!certified(&captured, &new, Some(&turn(&facts))));
    assert!(!certified(&Default::default(), &key, None));
    assert!(!certified(&captured, "four", None));
}

#[test]
fn output_rows_are_written_once() {
    assert!(output_index_current(Some(9), 9));
    assert!(!output_index_current(Some(8), 9) && !output_index_current(None, 9));
    assert!(!follows_batch("output_change"));
    assert!(follows_batch("tool_output") && follows_batch("turn_output"));
    let opens = |kind, stored: Option<&()>, turn| opens_output_row(kind, stored, turn, 9);
    for kind in ["output_change", "turn_output", "tool_output"] {
        assert!(opens(kind, None, Some(10)));
    }
    assert!(!opens("output_change", Some(&()), Some(4)));
    assert!(opens("turn_output", Some(&()), Some(9)) && !opens("turn_output", Some(&()), Some(10)));
    assert!(opens("tool_output", Some(&()), Some(10)) && opens("turn_output", Some(&()), None));
    assert_eq!(original_row(Some(&7)), OriginalRow::Kept(&7));
    assert_eq!(original_row::<()>(None), OriginalRow::Read);
    assert!(output_within(192, 193) && !output_within(193, 193) && !output_within(192, 194));
}

#[test]
fn a_caller_never_writes_a_log_field() {
    assert_eq!(field_base("record.work.fence"), 6);
    assert_eq!((field_base("record"), field_base("")), (6, 0));
    for name in [
        "_id",
        "$set",
        "document_schema_version",
        "agent_log_format",
        "agent_log_head_revision",
        "agent_log_x.y",
    ] {
        assert!(reserved_field::<()>(name, None), "{name}");
    }
    assert!(reserved_field("record.revision", Some(&())));
    for name in ["record.revision", "agent_logs", "", "id", "agent_log"] {
        assert!(!reserved_field::<()>(name, None), "{name}");
    }
    assert!(!reserved_field("record", Some(&())));
    let same = <Bson as PartialEq>::eq;
    let last = Bson::Int64(4);
    assert!(supplied_field_agrees(None, &last, same));
    assert!(supplied_field_agrees(Some(&Bson::Int64(4)), &last, same));
    assert!(!supplied_field_agrees(Some(&Bson::Int32(4)), &last, same));
}

#[test]
fn the_agent_write_is_bound_to_the_captured_row() {
    let legacy = log_envelope(SourceFormat::Legacy, "incarnation", 4);
    assert_eq!(legacy.version, ("document_schema_version", 1));
    assert_eq!(legacy.format, ("agent_log_format", None));
    assert_eq!(legacy.incarnation, ("agent_log_incarnation", None));
    assert_eq!(legacy.head, ("agent_log_head_revision", None));
    let segmented = log_envelope(SourceFormat::Segmented, "incarnation", 4);
    assert_eq!(segmented.version.1, 2);
    assert_eq!(segmented.format.1, Some(FORMAT));
    assert_eq!(segmented.incarnation.1, Some("incarnation"));
    assert_eq!(segmented.head.1, Some(4));

    let guard = agent_guard(CapturedAgent {
        id: "agent",
        revision: 7,
        last: 9,
        generation: Some(2),
        conversation: Some("conversation"),
        status: "ready",
        creation: ["key", "fingerprint", TIME],
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
    });
    assert_eq!(guard.id, ("_id", "agent"));
    assert_eq!(
        guard.positions,
        [
            ("revision", 7),
            ("record.revision", 7),
            ("last_seq", 9),
            ("record.conversation.last_seq", 9),
        ]
    );
    let generation = ("record.conversation.runtime_generation", Some(2));
    assert_eq!(guard.generation, generation);
    let conversation = ("record.conversation.conversation_id", Some("conversation"));
    assert_eq!(guard.conversation, conversation);
    assert_eq!(
        guard.names,
        [
            ("status", "ready"),
            ("creation_key", "key"),
            ("creation_fingerprint", "fingerprint"),
            ("record.created_at", TIME),
            ("owner", "owner"),
            ("sandbox_id", "sandbox"),
            ("workspace_id", "workspace"),
        ]
    );
    let seals = ["channel_history_seal", "channel_reuse_cleanup_execution"];
    assert_eq!(guard.absent, [seals[0], seals[1], QUARANTINE_FIELD]);

    assert_eq!(write_failure(false, true), WriteFailure::Conflict);
    assert_eq!(write_failure(true, true), WriteFailure::Driver);
    assert_eq!(write_failure(false, false), WriteFailure::Driver);
    assert!(queues_writes::<()>(None) && !queues_writes(Some(&())));
}

#[test]
fn a_staged_generation_belongs_to_one_lease() {
    let same = <Document as PartialEq>::eq;
    let (staged, changed) = (doc! { "head": 1_i64 }, doc! { "head": 2_i64 });
    assert!(staged_source_current(
        PointFormat::Legacy,
        &staged,
        &staged,
        same
    ));
    assert!(!staged_source_current(
        PointFormat::Legacy,
        &staged,
        &changed,
        same
    ));
    assert!(!staged_source_current(
        PointFormat::Segmented,
        &staged,
        &staged,
        same
    ));
    assert_eq!(staged_generation(7), Some(7));
    assert_eq!((staged_generation(0), staged_generation(-1)), (None, None));
    assert!(renews_lease(64) && renews_lease(128) && !renews_lease(63) && !renews_lease(65));
    use CommitResolution::{Committed, Failed, Retry, Unknown};
    assert_eq!(staged_commit::<()>(&Committed), StagedCommit::Renewed);
    assert_eq!(staged_commit(&Unknown(())), StagedCommit::Unresolved);
    assert_eq!(staged_commit(&Retry(())), StagedCommit::Abort);
    assert_eq!(staged_commit(&Failed(())), StagedCommit::Abort);
}

#[test]
fn a_commit_without_a_reply_stays_unknown() {
    use CommitResolution::{Committed, Failed, Retry, Unknown};
    assert_eq!(commit_result::<u8>(Committed), CommitResult::Stored);
    assert_eq!(commit_result(Unknown(1)), CommitResult::Unknown);
    assert_eq!(commit_result(Retry(2)), CommitResult::Conflict);
    assert_eq!(commit_result(Failed(3)), CommitResult::Failed(3));
}

#[test]
fn stored_output_rows_are_seen_as_their_own_kind() {
    use cma_core_store::agent_log_segments::{
        evidence::{identity, Evidence, EvidenceRecord},
        projection_output::tool_key,
    };
    use layer2_core::sandbox::agent_output_index::AgentOutputTool;
    let head = super::agent_log_segment_readback::published(&agent_at(9)).0;
    let key = tool_key(4, "call");
    // The envelope is always that of this tool, only the record differs.
    let stored = |record: EvidenceRecord| {
        bson::serialize_to_document(&Evidence {
            id: identity(&head, "tool_output", &key),
            format_version: 1,
            agent_id: head.agent_id.clone(),
            incarnation: head.incarnation.clone(),
            evidence_generation: head.evidence_generation.clone(),
            kind: "tool_output".into(),
            entity_key: key.clone(),
            through_seq: head.last_seq,
            head_revision: head.revision,
            record,
            turn_sequence: None,
            change_ordinal: None,
        })
        .unwrap()
    };
    for record in super::agent_log_event_views::every_record() {
        let (index, tool) = match &record {
            EvidenceRecord::TurnOutput { index } => (Some(index.clone()), None),
            EvidenceRecord::ToolOutput { tool } => (None, Some(tool.clone())),
            _ => (None, None),
        };
        let name = format!("{record:?}");
        let row = stored(record.clone());
        assert_eq!(turn_index(record), index, "{name}");
        match (stored_tool(&head, &key, Some(row)), tool) {
            (Ok(Some(read)), Some(tool)) => assert_eq!(read, tool),
            (Err(SandboxStoreError::Corrupt(_)), None) => {}
            (read, _) => panic!("{name}: {read:?}"),
        }
    }
    assert!(matches!(stored_tool(&head, &key, None), Ok(None)));
    let tool = super::agent_log_event_views::stored_tool_output();
    assert!(matches!(supplied_tool(None, None), AgentOutputTool::None));
    assert!(matches!(
        supplied_tool(None, Some(&tool)),
        AgentOutputTool::None
    ));
    assert!(matches!(
        supplied_tool(Some("call"), None),
        AgentOutputTool::Absent
    ));
    let AgentOutputTool::Stored(stored) = supplied_tool(Some("call"), Some(&tool)) else {
        panic!("a stored tool row is not supplied");
    };
    assert_eq!(stored, &tool);
}

#[test]
fn a_refused_recovery_names_its_format() {
    let legacy = recovery_refusal(SourceFormat::Legacy);
    assert_eq!(
        legacy,
        "storage recovery must preserve conversation state and remain non-ready"
    );
    assert_eq!(
        recovery_refusal(SourceFormat::Segmented),
        format!("segmented {legacy}")
    );
}

#[test]
fn a_refused_staging_batch_keeps_its_kind() {
    use cma_core_store::agent_log_storage::staged_evidence::BatchWriteError;
    super::agent_log_refusals::assert_refusals(
        |refusal| match batch_error(BatchWriteError::Domain(refusal.clone())) {
            TransactionLogError::Domain(kept) => {
                (kept.to_string() == refusal.to_string()).to_string()
            }
            TransactionLogError::Driver(_) => "driver".into(),
        },
        &[],
        "true",
    );
    let driver = BatchWriteError::Driver(Error::custom("private"));
    assert!(matches!(
        batch_error(driver),
        TransactionLogError::Driver(_)
    ));
}

#[test]
fn a_log_envelope_keeps_its_planned_fields() {
    let fields = |source, absent: fn(Option<Bson>) -> Option<Bson>| {
        envelope_fields(&log_envelope(source, "incarnation", 8), absent)
    };
    let left_out = |value| value;
    let named = |value: Option<Bson>| Some(value.unwrap_or(Bson::Null));
    let segmented = doc! {
        "document_schema_version": 2_i64, "agent_log_format": "segmented_v1",
        "agent_log_incarnation": "incarnation", "agent_log_head_revision": 8_i64,
    };
    assert_eq!(fields(SourceFormat::Segmented, left_out), segmented);
    assert_eq!(fields(SourceFormat::Segmented, named), segmented);
    let legacy = fields(SourceFormat::Legacy, left_out);
    assert_eq!(legacy, doc! { "document_schema_version": 1_i64 });
    let legacy = fields(SourceFormat::Legacy, named);
    assert_eq!(
        legacy,
        doc! {
            "document_schema_version": 1_i64, "agent_log_format": Bson::Null,
            "agent_log_incarnation": Bson::Null, "agent_log_head_revision": Bson::Null,
        }
    );
    assert!(legacy.keys().eq(segmented.keys()), "the order stays");
}
