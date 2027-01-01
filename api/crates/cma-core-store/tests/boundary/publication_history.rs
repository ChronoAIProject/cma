//! The history of one publication, with a real Agent, a real kept summary and the log rows of a peer.
use super::{
    agent_log_events::every_event,
    history_log::{summary, HistoryLog},
    mongo_peer::{found, Peer},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{writer_plan::AppendCapacity, TransactionLogError},
    agent_log_storage::{
        metadata::{hash_raw, history_identity},
        scan_telemetry::ScanCaller,
        LogIntegrity, INTEGRITY_FIELD, QUARANTINE_FIELD,
    },
    agent_worker_transaction::{
        publication_history::{
            logged_step, publication_operation, read, rules, scan_caller, snapshot_key,
            AttemptHistory, History, PublishedWork, Selection,
        },
        retry_audit::{
            telemetry::{ReadDecision, WorkerStep},
            RetryAudits,
        },
    },
};
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{plan_agent_repeated_failure, AgentWorkMutation, SandboxStoreError},
    Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind, AgentStatus,
};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use mongodb::{
    bson::{doc, serialize_to_bson, Bson, Document, RawDocumentBuf},
    ClientSession,
};
use rules::*;
use serde_json::json;
use std::{sync::Arc, time::Instant};

const BEFORE: &str = "2026-12-31T00:00:00Z";
const AT: &str = "2026-12-31T00:01:00Z";
const READY: &str = "2026-12-31T00:02:00Z";

pub(super) const OPERATIONS: [MajorOpKind; 13] = [
    MajorOpKind::ClaimPreparedSandbox,
    MajorOpKind::ProvisionSandbox,
    MajorOpKind::CreateWorkspace,
    MajorOpKind::RemoveWorkspace,
    MajorOpKind::StartAgent,
    MajorOpKind::Turn,
    MajorOpKind::StopAgent,
    MajorOpKind::RestartAgent,
    MajorOpKind::DeleteAgent,
    MajorOpKind::PauseSandbox,
    MajorOpKind::ReviveSandbox,
    MajorOpKind::UpdateSandboxImage,
    MajorOpKind::RetireSandbox,
];
const AGENT_OPERATIONS: [MajorOpKind; 5] = [
    MajorOpKind::StartAgent,
    MajorOpKind::Turn,
    MajorOpKind::StopAgent,
    MajorOpKind::RestartAgent,
    MajorOpKind::DeleteAgent,
];
pub(super) const STATUSES: [AgentStatus; 11] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
    AgentStatus::Stopping,
    AgentStatus::Stopped,
    AgentStatus::Restarting,
    AgentStatus::Deleting,
    AgentStatus::Failed,
    AgentStatus::Deleted,
];

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    let mut lease =
        ActiveOpLease::successor(None, "operation".into(), kind, "member".into(), 1_000).unwrap();
    lease.op_fence = 3;
    lease.lease_until_ms = i64::MAX;
    lease.deadline_at_ms = i64::MAX;
    lease
}

fn entry(agent: &Agent, seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: BEFORE.into(),
        kind,
    }
}

fn failed_close() -> AgentLogKind {
    AgentLogKind::Historical {
        preparation_failure: None,
        payload: json!({
            "type": "work_step_failed",
            "step": "close_process",
            "failure": {"class": "unavailable", "detail": "no answer"},
        }),
    }
}

/// A stopping Agent with its log: the creation, and one failed close.
pub(super) fn stopping() -> (Agent, Vec<AgentLogEntry>) {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Stopping;
    agent.revision = 5;
    agent.conversation.runtime_generation = None;
    agent.conversation.last_seq = 2;
    agent.updated_at = BEFORE.into();
    agent.work.ready_at = BEFORE.into();
    agent.hydrate_operation_lease(Some(lease(MajorOpKind::StopAgent)));
    let created = AgentLogKind::Created {
        workspace_id: agent.workspace_id.clone(),
        worktree_id: agent.creation_worktree_id().clone(),
    };
    let log = vec![entry(&agent, 1, created), entry(&agent, 2, failed_close())];
    (agent, log)
}

/// The Agent row, with a stored proof of this log.
pub(super) fn stored(agent: &Agent, log: &[AgentLogEntry]) -> Document {
    let raw: Vec<_> = log
        .iter()
        .map(|entry| RawDocumentBuf::try_from(&log_document(entry).unwrap()).unwrap())
        .collect();
    let proof = LogIntegrity {
        head_seq: agent.conversation.last_seq,
        entry_count: agent.conversation.last_seq,
        encoded_bytes: raw.iter().map(|raw| raw.as_bytes().len()).sum(),
        head_hash: hash_raw(raw.last().unwrap().as_bytes()),
        bound_agent_revision: agent.revision,
        history_identity: history_identity(agent),
        semantic: AgentLogCheckpoint::from_entries(agent, log).unwrap(),
    };
    doc! {
        "document_schema_version": 1_i64,
        INTEGRITY_FIELD: proof.to_document().unwrap(),
        "op_lease": serialize_to_bson(agent.operation_lease().unwrap()).unwrap(),
    }
}

/// The first failed close of this Agent, as one new entry.
fn first_failure(agent: &Agent) -> AgentWorkMutation {
    let mut next = agent.clone();
    next.work.attempts += 1;
    next.updated_at = AT.into();
    next.revision += 1;
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "member".into(),
        fence: 3,
        agent: next,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs: vec![failed_close()],
    }
}

/// The same failure again, without a new entry.
pub(super) fn repeated_failure(agent: &Agent, marker: &AgentLogEntry) -> AgentWorkMutation {
    let last = Some(marker);
    plan_agent_repeated_failure(agent, last, "unavailable", "member", 3, AT, READY)
        .unwrap()
        .unwrap()
        .mutation
}

/// What the database holds, how the publication was selected, and what the process remembers.
struct Case {
    agent: Agent,
    row: Document,
    head: AgentLogEntry,
    mutation: AgentWorkMutation,
    marker: Option<AgentLogEntry>,
    ordinary: bool,
    reconciles: bool,
    single_marker: bool,
    bounded: bool,
    cohort: bool,
    audited: bool,
    answers: bool,
    log: Result<Vec<AgentLogEntry>, TransactionLogError>,
}

impl Case {
    /// The first failed close, under a kept summary and without an audit.
    fn first() -> Self {
        let (agent, log) = stopping();
        Self {
            row: stored(&agent, &log),
            head: log[1].clone(),
            mutation: first_failure(&agent),
            marker: None,
            ordinary: true,
            reconciles: false,
            single_marker: false,
            bounded: true,
            cohort: true,
            audited: false,
            answers: true,
            log: Ok(log),
            agent,
        }
    }

    /// The same failure again, after a recent audit.
    fn repeated() -> Self {
        let first = Self::first();
        Self {
            mutation: repeated_failure(&first.agent, &first.head),
            marker: Some(first.head.clone()),
            single_marker: true,
            audited: true,
            ..first
        }
    }

    async fn start(self) -> Attempt {
        let (head, answers) = (log_document(&self.head).unwrap(), self.answers);
        let peer = Peer::start(move |command| {
            if !answers {
                return Some(doc! {"ok": 0, "code": 8000, "errmsg": "refused"});
            }
            let point = command.get_document("filter").ok()?.contains_key("_id");
            found(command, if point { vec![head.clone()] } else { vec![] })
        })
        .await;
        let audits = RetryAudits::default();
        if self.audited {
            audits.record(&self.agent, Instant::now());
        }
        Attempt {
            store: HistoryLog::new(&peer, Ok(vec![])).in_cohort(self.cohort),
            session: peer.client.start_session().await.unwrap(),
            cache: AttemptHistory::default(),
            peer,
            audits,
            case: self,
        }
    }
}

struct Attempt {
    case: Case,
    peer: Peer,
    store: HistoryLog,
    session: ClientSession,
    cache: AttemptHistory,
    audits: RetryAudits,
}

impl Attempt {
    async fn read(&mut self) -> Result<Arc<History>, TransactionLogError> {
        let case = &mut self.case;
        let last = case.head.clone();
        self.store
            .answer(std::mem::replace(&mut case.log, Ok(vec![last])));
        let work = PublishedWork {
            current: &case.agent,
            row: &case.row,
            mutation: &case.mutation,
            selection: Selection {
                ordinary: case.ordinary,
                repeated_marker: case.marker.as_ref(),
                reconciles_connection: case.reconciles,
            },
            single_marker: case.single_marker,
            bounded_retries: case.bounded,
            audits: &self.audits,
        };
        read(&self.store, work, &mut self.cache, &mut self.session).await
    }

    /// The callers of the complete scans and the number of single reads since the last call.
    fn reads(&self) -> (Vec<ScanCaller>, usize) {
        let scans = self.store.scans();
        for (_, agent, through, policy) in &scans {
            assert_eq!(
                (agent.as_str(), *through, *policy),
                ("agt_fixture", 2, "quarantine")
            );
        }
        let callers = scans.into_iter().map(|(caller, ..)| caller).collect();
        (callers, self.peer.sent().len())
    }
}

const STOP: ScanCaller = ScanCaller::WorkerPublication(MajorOpKind::StopAgent);

/// The label values of one counter that is not zero, with its value.
fn counted(metrics: &PrometheusHandle, name: &str, label: &str) -> Vec<(String, String)> {
    let start = format!("{label}=\"");
    let rendered = metrics.render();
    let mut found: Vec<_> = rendered
        .lines()
        .filter(|line| line.starts_with(name) && !line.ends_with(" 0"))
        .map(|line| {
            let value = line.split(&start).nth(1).unwrap();
            let count = line.rsplit_once(' ').unwrap().1;
            (value.split('"').next().unwrap().into(), count.into())
        })
        .collect();
    found.sort_unstable();
    found
}

fn one(label: &str) -> Vec<(String, String)> {
    vec![(label.into(), "1".into())]
}

const DECISIONS: &str = "cma_agent_close_retry_verification_total{";
const AUDITS: &str = "cma_agent_retry_audits_total{";

#[test]
fn only_the_holder_of_a_stored_operation_publishes_for_it() {
    for kind in OPERATIONS {
        let stored = lease(kind);
        let expected = AGENT_OPERATIONS.contains(&kind).then_some(kind);
        let row = doc! {"op_lease": serialize_to_bson(&stored).unwrap()};
        assert_eq!(publication_operation(&row, "member", 3), expected);
        assert_eq!(publication_operation(&row, "other", 3), None, "{kind:?}");
        assert_eq!(publication_operation(&row, "member", 2), None, "{kind:?}");
        assert_eq!(publication_operation(&row, "member", 4), None, "{kind:?}");
    }
    let changed = |change: fn(&mut ActiveOpLease)| {
        let mut stored = lease(MajorOpKind::StopAgent);
        change(&mut stored);
        doc! {"op_lease": serialize_to_bson(&stored).unwrap()}
    };
    let unnamed = changed(|lease| lease.op_id.clear());
    assert_eq!(publication_operation(&unnamed, "member", 3), None);
    let unowned = changed(|lease| lease.owner_member.clear());
    assert_eq!(publication_operation(&unowned, "", 3), None);
    let unfenced = changed(|lease| lease.op_fence = 0);
    assert_eq!(publication_operation(&unfenced, "member", 0), None);
    for (first, expected) in [
        (2, Some(MajorOpKind::StopAgent)),
        (3, Some(MajorOpKind::StopAgent)),
        (4, None),
        (0, None),
    ] {
        let mut row = changed(|_| ());
        let stored = row.get_document_mut("op_lease").unwrap();
        stored.insert("admitted_fence", first);
        assert_eq!(
            publication_operation(&row, "member", 3),
            expected,
            "{first}"
        );
    }
    for row in [
        doc! {},
        doc! {"op_lease": Bson::Null},
        doc! {"op_lease": {"op_id": "operation"}},
    ] {
        assert_eq!(publication_operation(&row, "member", 3), None);
    }
}

#[test]
fn publication_labels_require_the_persisted_agent_operation_and_matching_claim() {
    let row = |kind| {
        let lease =
            ActiveOpLease::successor(None, "operation".into(), kind, "holder".into(), 0).unwrap();
        doc! {"op_lease": record_bson(&lease).unwrap()}
    };
    let stop = row(MajorOpKind::StopAgent);
    assert_eq!(
        publication_operation(&stop, "holder", 1),
        Some(MajorOpKind::StopAgent),
    );
    assert_eq!(publication_operation(&stop, "previous-holder", 1), None);
    assert_eq!(publication_operation(&stop, "holder", 2), None);
    assert_eq!(
        publication_operation(&row(MajorOpKind::PauseSandbox), "holder", 1),
        None,
    );
    let settled = doc! {"op_lease": {"op_fence": 1_i64}};
    assert_eq!(publication_operation(&settled, "holder", 1), None);
    assert_eq!(publication_operation(&Document::new(), "holder", 1), None);
}

#[test]
fn a_repeated_failure_needs_the_last_entry() {
    for (cleanup, marked, entries, last, repeat) in [
        (false, false, 0, false, false),
        (false, false, 1, false, false),
        (true, false, 0, true, true),
        (true, false, 1, true, false),
        (false, true, 0, true, true),
        (false, true, 1, true, false),
        (true, true, 0, true, true),
        (true, true, 2, true, false),
    ] {
        assert_eq!(
            marker_need(cleanup, marked, entries),
            MarkerNeed { last, repeat }
        );
    }
}

#[test]
fn a_full_log_is_settled_by_its_operation() {
    let ordinary = marker_need(false, false, 1);
    let cleanup = marker_need(true, false, 0);
    let marked = marker_need(true, true, 0);
    for kind in AGENT_OPERATIONS {
        let settlement = HistoryReader::Settlement(kind);
        let publication = HistoryReader::Publication(kind);
        for (need, has_marker, full, expected) in [
            (ordinary, false, false, publication),
            (ordinary, false, true, settlement),
            (cleanup, false, false, settlement),
            (cleanup, false, true, settlement),
            (marked, true, false, publication),
            (marked, true, true, settlement),
        ] {
            let reader = |reconciles, operation| {
                history_reader(reconciles, need, has_marker, full, operation)
            };
            assert_eq!(reader(false, Some(kind)), expected);
            assert_eq!(reader(false, None), HistoryReader::Other);
            assert_eq!(reader(true, Some(kind)), HistoryReader::Conversation);
            assert_eq!(reader(true, None), HistoryReader::Conversation);
        }
    }
}

#[test]
fn only_a_running_stop_is_held() {
    for kind in OPERATIONS {
        let stored = lease(kind);
        let stop = kind == MajorOpKind::StopAgent;
        assert_eq!(holds_stop(Some(stored.observe()), "member", 3), stop);
        assert!(!holds_stop(Some(stored.observe()), "other", 3));
        assert!(!holds_stop(Some(stored.observe()), "member", 4));
        let mut waiting = stored.clone();
        waiting.phase = OpExecPhase::FencingRollback;
        assert!(!holds_stop(Some(waiting.observe()), "member", 3));
    }
    assert!(!holds_stop(None, "member", 3));
}

#[test]
fn the_first_failed_close_changes_only_the_log() {
    let close = LoggedStep {
        kind: Some("work_step_failed"),
        step: Some("close_process"),
    };
    let failure = CloseFailure {
        ordinary: true,
        single_marker: false,
        current: AgentStatus::Stopping,
        next: AgentStatus::Stopping,
        holds_stop: true,
        same_lease: true,
        entries: 9,
        limit: 10,
        changes_worktree: false,
        writes_event: false,
        space: AppendCapacity::Normal,
        logged: Some(close),
    };
    assert!(first_close_failure(failure));
    for status in STATUSES {
        let stopping = status == AgentStatus::Stopping;
        let current = CloseFailure {
            current: status,
            ..failure
        };
        let next = CloseFailure {
            next: status,
            ..failure
        };
        assert_eq!(first_close_failure(current), stopping, "{status:?}");
        assert_eq!(first_close_failure(next), stopping, "{status:?}");
    }
    let changes: [(&str, fn(&mut CloseFailure<'_>)); 13] = [
        ("prepared", |failure| failure.ordinary = false),
        ("single marker", |failure| failure.single_marker = true),
        ("no Stop", |failure| failure.holds_stop = false),
        ("another lease", |failure| failure.same_lease = false),
        ("full", |failure| failure.entries = 10),
        ("Worktree", |failure| failure.changes_worktree = true),
        ("event", |failure| failure.writes_event = true),
        ("reserve", |failure| {
            failure.space = AppendCapacity::StopOrFailure;
        }),
        ("no entry", |failure| failure.logged = None),
        ("another type", |failure| {
            failure.logged.as_mut().unwrap().kind = Some("work_step_completed");
        }),
        ("no type", |failure| {
            failure.logged.as_mut().unwrap().kind = None;
        }),
        ("another step", |failure| {
            failure.logged.as_mut().unwrap().step = Some("remove_worktree");
        }),
        ("no step", |failure| {
            failure.logged.as_mut().unwrap().step = None;
        }),
    ];
    for (name, change) in changes {
        let mut changed = failure;
        change(&mut changed);
        assert!(!first_close_failure(changed), "{name}");
    }
}

#[test]
fn a_close_retry_belongs_to_a_held_stop() {
    let stop = HistoryReader::Publication(MajorOpKind::StopAgent);
    let stopping = AgentStatus::Stopping;
    for (first, same) in [(true, false), (false, true), (true, true)] {
        assert!(close_retry(true, stop, stopping, true, first, same));
        assert!(!close_retry(false, stop, stopping, true, first, same));
        assert!(!close_retry(true, stop, stopping, false, first, same));
    }
    assert!(!close_retry(true, stop, stopping, true, false, false));
    for status in STATUSES {
        let expected = status == stopping;
        assert_eq!(close_retry(true, stop, status, true, true, true), expected);
    }
    for kind in AGENT_OPERATIONS {
        let publication = HistoryReader::Publication(kind);
        assert_eq!(
            close_retry(true, publication, stopping, true, true, true),
            kind == MajorOpKind::StopAgent
        );
        let settlement = HistoryReader::Settlement(kind);
        assert!(!close_retry(true, settlement, stopping, true, true, true));
    }
    for reader in [HistoryReader::Conversation, HistoryReader::Other] {
        assert!(!close_retry(true, reader, stopping, true, true, true));
    }
}

#[test]
fn a_bounded_read_needs_its_switch() {
    let flags = [false, true];
    for ordinary in flags {
        for retry in flags {
            for enabled in flags {
                for cohort in flags {
                    let read = bounded_read(ordinary, retry, enabled, cohort);
                    let selected = matches!(
                        (ordinary, retry, enabled, cohort),
                        (true, true, _, true) | (true, _, true, true)
                    );
                    let bounded = matches!((ordinary, enabled, cohort), (true, true, true));
                    assert_eq!(read, BoundedRead { selected, bounded });
                }
            }
        }
    }
}

#[test]
fn every_complete_read_names_its_reason() {
    let bounded = BoundedRead {
        selected: true,
        bounded: true,
    };
    let selected = BoundedRead {
        selected: true,
        bounded: false,
    };
    let excluded = BoundedRead {
        selected: false,
        bounded: false,
    };
    let complete = HistoryRead::Complete;
    for (ordinary, first, repeat, recent, enabled, read, expected) in [
        (true, true, false, false, true, bounded, HistoryRead::Kept),
        (true, false, true, true, true, bounded, HistoryRead::Kept),
        (
            true,
            false,
            true,
            false,
            true,
            bounded,
            complete(ReadDecision::AuditDue),
        ),
        (
            true,
            false,
            false,
            true,
            true,
            bounded,
            complete(ReadDecision::FullRequired),
        ),
        (
            false,
            false,
            true,
            true,
            true,
            excluded,
            complete(ReadDecision::FullRequired),
        ),
        (
            true,
            true,
            false,
            false,
            false,
            selected,
            complete(ReadDecision::FlagDisabled),
        ),
        (
            true,
            false,
            true,
            true,
            false,
            excluded,
            complete(ReadDecision::FlagDisabled),
        ),
        (
            true,
            true,
            false,
            false,
            true,
            excluded,
            complete(ReadDecision::CohortExcluded),
        ),
        (
            true,
            false,
            true,
            true,
            true,
            excluded,
            complete(ReadDecision::CohortExcluded),
        ),
    ] {
        assert_eq!(
            history_read(ordinary, first, repeat, || recent, enabled, read),
            expected
        );
    }
}

#[test]
fn another_last_entry_is_a_marker_conflict() {
    for (retry, marked, same, expected) in [
        (true, true, false, ReadDecision::MarkerConflict),
        (true, true, true, ReadDecision::Proof),
        (true, false, false, ReadDecision::Proof),
        (true, false, true, ReadDecision::Proof),
        (false, true, false, ReadDecision::Proof),
        (false, true, true, ReadDecision::Proof),
        (false, false, false, ReadDecision::Proof),
        (false, false, true, ReadDecision::Proof),
    ] {
        assert_eq!(proof_decision(retry, marked, same), expected);
    }
}

/// Every reader with its scan caller, its diagnosed work and whether it settles a full log.
fn readers() -> Vec<(HistoryReader, ScanCaller, &'static str, bool)> {
    let mut readers = vec![
        (
            HistoryReader::Conversation,
            ScanCaller::ConversationPublication,
            "conversation_publication",
            false,
        ),
        (
            HistoryReader::Other,
            ScanCaller::Other,
            "worker_publication",
            false,
        ),
    ];
    for kind in OPERATIONS {
        readers.push((
            HistoryReader::Settlement(kind),
            ScanCaller::CapacitySettlement(kind),
            "capacity_settlement",
            true,
        ));
        readers.push((
            HistoryReader::Publication(kind),
            ScanCaller::WorkerPublication(kind),
            "worker_publication",
            false,
        ));
    }
    readers
}

#[test]
fn every_reader_has_its_own_scan_caller() {
    for (reader, caller, _, _) in readers() {
        assert_eq!(scan_caller(reader), caller);
    }
}

#[test]
fn each_reader_has_its_label() {
    for (reader, _, label, _) in readers() {
        assert_eq!(work_label(reader), label, "{reader:?}");
    }
}

#[test]
fn only_a_settlement_counts_its_step() {
    for (reader, _, _, settles) in readers() {
        let expected = if settles {
            WorkerStep::CapacitySettlement("step")
        } else {
            WorkerStep::Other("step")
        };
        assert_eq!(audit_step(reader, "step"), expected, "{reader:?}");
    }
}

#[test]
fn only_the_head_is_the_last_entry() {
    for (last, sequence, head, expected) in [
        (true, 7, 7, true),
        (true, 6, 7, false),
        (true, 8, 7, false),
        (false, 7, 7, false),
    ] {
        let need = MarkerNeed {
            last,
            repeat: false,
        };
        assert_eq!(is_last_entry(need, sequence, head), expected);
    }
}

#[test]
fn only_a_single_historical_entry_is_a_step() {
    let failed = failed_close();
    let step = logged_step(std::slice::from_ref(&failed)).unwrap();
    assert_eq!(step.kind, Some("work_step_failed"));
    assert_eq!(step.step, Some("close_process"));
    assert!(logged_step(&[]).is_none());
    assert!(logged_step(&[failed.clone(), failed]).is_none());
    let bare = AgentLogKind::Historical {
        preparation_failure: None,
        payload: json!({"type": 1}),
    };
    let step = logged_step(std::slice::from_ref(&bare)).unwrap();
    assert!(step.kind.is_none() && step.step.is_none());
    for (name, event) in every_event() {
        let historical = matches!(event, AgentLogKind::Historical { .. });
        let step = logged_step(std::slice::from_ref(&event));
        assert_eq!(step.is_some(), historical, "{name}");
    }
}

#[test]
fn a_stored_proof_is_compared_with_its_absent_fields() {
    let (agent, log) = stopping();
    let row = stored(&agent, &log);
    let key = snapshot_key(&row).unwrap();
    let with = |field: &str, value: Bson| {
        let mut changed = row.clone();
        changed.insert(field, value);
        snapshot_key(&changed).unwrap()
    };
    assert_eq!(with("revision", Bson::Int64(9)), key);
    for field in [INTEGRITY_FIELD, QUARANTINE_FIELD, "op_lease"] {
        let null = with(field, Bson::Null);
        assert_ne!(null, key, "{field}");
        assert_ne!(with(field, Bson::Int64(1)), null, "{field}");
        let mut absent = row.clone();
        absent.remove(field);
        assert_ne!(snapshot_key(&absent).unwrap(), null, "{field}");
    }
}

#[tokio::test]
async fn a_first_failure_uses_the_kept_summary() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _observation = metrics::set_default_local_recorder(&recorder);
    let mut attempt = Case::first().start().await;
    let history = attempt.read().await.unwrap();
    assert_eq!(history.summary.entry_count(), 2);
    assert!(history.entries.is_empty() && history.last.is_none());
    assert_eq!(
        attempt.reads(),
        (vec![], 2),
        "the last entry and any later one"
    );
    assert_eq!(counted(&metrics, DECISIONS, "decision"), one("proof"));
    assert!(counted(&metrics, AUDITS, "outcome").is_empty());
}

#[tokio::test]
async fn a_repeated_failure_is_compared_with_the_stored_end() {
    for (stored_again, decision) in [(false, "proof"), (true, "marker_conflict")] {
        let recorder = PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let _observation = metrics::set_default_local_recorder(&recorder);
        let mut case = Case::repeated();
        if stored_again {
            let (agent, mut log) = stopping();
            log[1].appended_at = AT.into();
            case.row = stored(&agent, &log);
            case.head = log[1].clone();
        }
        let head = case.head.clone();
        let mut attempt = case.start().await;
        let history = attempt.read().await.unwrap();
        assert_eq!(history.last, Some(head));
        assert!(history.entries.is_empty());
        assert_eq!(attempt.reads(), (vec![], 3), "the proof and the last entry");
        assert_eq!(counted(&metrics, DECISIONS, "decision"), one(decision));
        assert_eq!(counted(&metrics, AUDITS, "outcome"), one("skipped_proof"));
    }
}

#[tokio::test]
async fn every_other_read_scans_the_complete_log_for_its_reason() {
    let changes: [(&str, fn(&mut Case), usize, Option<&str>); 5] = [
        (
            "no recent audit",
            |case| case.audited = false,
            0,
            Some("audit_due"),
        ),
        (
            "switched off",
            |case| case.bounded = false,
            0,
            Some("flag_disabled"),
        ),
        (
            "another cohort",
            |case| case.cohort = false,
            0,
            Some("cohort_excluded"),
        ),
        (
            "no stored proof",
            |case| {
                case.row.remove(INTEGRITY_FIELD);
            },
            0,
            Some("proof_fallback"),
        ),
        ("prepared", |case| case.ordinary = false, 0, None),
    ];
    for (name, change, points, decision) in changes {
        let recorder = PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let _observation = metrics::set_default_local_recorder(&recorder);
        let mut case = Case::repeated();
        change(&mut case);
        let (head, log) = (case.head.clone(), stopping().1);
        let mut attempt = case.start().await;
        let history = attempt.read().await.unwrap();
        assert_eq!(attempt.reads(), (vec![STOP], points), "{name}");
        assert_eq!(history.summary.entry_count(), summary().entry_count());
        assert_eq!(history.entries, log, "{name}");
        assert_eq!(history.last, Some(head), "{name}");
        let expected = decision.map(one).unwrap_or_default();
        assert_eq!(counted(&metrics, DECISIONS, "decision"), expected, "{name}");
        assert_eq!(attempt.store.aborts(), 0, "{name}");
    }
}

/// Even an empty mark blocks the kept proof. The transaction ends before the mark is written again.
#[tokio::test]
async fn a_quarantined_log_is_refused_without_a_scan() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _observation = metrics::set_default_local_recorder(&recorder);
    let mut case = Case::repeated();
    case.row.insert(QUARANTINE_FIELD, Bson::Null);
    case.row.insert("last", 2_i64);
    let mut attempt = case.start().await;
    let refusal = attempt.read().await.err();
    assert!(
        matches!(&refusal, Some(TransactionLogError::Domain(SandboxStoreError::Corrupt(text)))
            if text == "Agent log integrity is quarantined"),
        "{refusal:?}"
    );
    assert_eq!(attempt.store.aborts(), 1);
    assert!(attempt.store.scans().is_empty());
    let sent = attempt.peer.sent();
    let names: Vec<_> = sent
        .iter()
        .map(|command| command.keys().next().unwrap())
        .collect();
    assert_eq!(names, ["update"], "only the mark is written");
    let decisions = counted(&metrics, DECISIONS, "decision");
    assert_eq!(decisions, one("proof_error"));
}

#[tokio::test]
async fn a_reconciled_connection_scans_for_its_conversation() {
    let mut case = Case::first();
    case.reconciles = true;
    case.ordinary = false;
    let mut attempt = case.start().await;
    let history = attempt.read().await.unwrap();
    let caller = ScanCaller::ConversationPublication;
    assert_eq!(attempt.reads(), (vec![caller], 0));
    assert_eq!(history.entries.len(), 2);
    assert!(
        history.last.is_none(),
        "no marker asks for the end of the log"
    );
}

#[tokio::test]
async fn an_aborted_attempt_is_used_again_only_unchanged() {
    for same_agent in [false, true] {
        for same_proof in [false, true] {
            for same_reader in [false, true] {
                assert_eq!(
                    reuses_attempt(same_agent, same_proof, same_reader),
                    matches!((same_agent, same_proof, same_reader), (true, true, true))
                );
            }
        }
    }
    let recorder = PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _observation = metrics::set_default_local_recorder(&recorder);
    let mut attempt = Case::repeated().start().await;
    let first = attempt.read().await.unwrap();
    attempt.reads();
    let again = attempt.read().await.unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(attempt.reads(), (vec![], 0));
    let reused = counted(&metrics, DECISIONS, "decision");
    assert_eq!(reused, [one("conflict_reuse"), one("proof")].concat());
    let skipped = counted(&metrics, AUDITS, "outcome");
    let expected = [one("skipped_conflict_reuse"), one("skipped_proof")].concat();
    assert_eq!(skipped, expected);

    let changes: [(&str, fn(&mut Case)); 3] = [
        ("another lease", |case| {
            let lease = case.row.get_document_mut("op_lease").unwrap();
            lease.insert("lease_until_ms", i64::MAX - 1);
        }),
        ("another Agent", |case| case.agent.profile.revision += 1),
        ("another reader", |case| case.reconciles = true),
    ];
    for (name, change) in changes {
        let mut attempt = Case::repeated().start().await;
        let first = attempt.read().await.unwrap();
        attempt.reads();
        change(&mut attempt.case);
        let again = attempt.read().await.unwrap();
        assert!(!Arc::ptr_eq(&first, &again), "{name}");
        assert_ne!(attempt.reads(), (vec![], 0), "{name}");
    }
}

#[tokio::test]
async fn an_audit_is_counted_once() {
    assert!(counts_audit(true, false));
    assert!(!counts_audit(true, true));
    assert!(!counts_audit(false, false));
    assert!(!counts_audit(false, true));
    let recorder = PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _observation = metrics::set_default_local_recorder(&recorder);
    let mut kept = Case::repeated().start().await;
    kept.read().await.unwrap().audited();
    assert_eq!(counted(&metrics, AUDITS, "outcome"), one("skipped_proof"));
    let mut case = Case::repeated();
    case.audited = false;
    let history = case.start().await.read().await.unwrap();
    history.audited();
    history.audited();
    let counted = counted(&metrics, AUDITS, "outcome");
    assert_eq!(
        counted,
        [one("completed_full"), one("skipped_proof")].concat()
    );
}

#[tokio::test]
async fn a_committed_audit_is_remembered() {
    let mut case = Case::repeated();
    case.audited = false;
    let mut attempt = case.start().await;
    attempt.cache.committed(&attempt.audits);
    assert!(!attempt.audits.recent(&attempt.case.agent), "nothing read");
    attempt.read().await.unwrap();
    assert!(!attempt.audits.recent(&attempt.case.agent), "not committed");
    attempt.cache.committed(&attempt.audits);
    assert!(attempt.audits.recent(&attempt.case.agent));

    let mut first = Case::first().start().await;
    first.read().await.unwrap();
    first.cache.committed(&first.audits);
    assert!(
        !first.audits.recent(&first.case.agent),
        "a kept summary is no audit"
    );
}

#[tokio::test]
async fn a_failed_read_keeps_its_error_and_nothing_to_reuse() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _observation = metrics::set_default_local_recorder(&recorder);
    let mut silent = Case::repeated();
    silent.answers = false;
    let error = silent.start().await.read().await.err().unwrap();
    assert!(matches!(error, TransactionLogError::Driver(_)));
    assert_eq!(counted(&metrics, DECISIONS, "decision"), one("proof_error"));

    let mut refused = Case::repeated();
    refused.audited = false;
    refused.log = Err(TransactionLogError::Domain(
        SandboxStoreError::AgentLogCapacityExceeded,
    ));
    let mut attempt = refused.start().await;
    let error = attempt.read().await.err().unwrap();
    assert!(matches!(
        error,
        TransactionLogError::Domain(SandboxStoreError::AgentLogCapacityExceeded)
    ));
    attempt.reads();
    attempt.read().await.unwrap();
    assert_eq!(
        attempt.reads(),
        (vec![STOP], 0),
        "the failed read is not used again"
    );
}

#[test]
fn an_audit_is_asked_only_for_a_bounded_repetition() {
    for bits in 0..8_u8 {
        let [bounded, first, repeat] = [1, 2, 4].map(|bit| bits & bit != 0);
        let read = BoundedRead {
            selected: true,
            bounded,
        };
        let mut asked = false;
        let recent = || {
            asked = true;
            true
        };
        let planned = history_read(true, first, repeat, recent, true, read);
        assert_eq!(asked, bits == 5, "{bits}");
        assert_eq!(planned == HistoryRead::Kept, bounded && (first || repeat));
    }
}
