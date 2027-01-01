//! One work step is applied in the order of its transaction, and ends at its first refusal.
use super::{
    adoption_staging::source,
    adoption_store::leased,
    history_log::HistoryLog,
    inspection_settlement::driver_error,
    mongo_peer::{found, Peer},
    owner_stop::{append_event, settle_budget, steps, LINEAGE},
    publication_history::{repeated_failure, stopping},
    publication_step::worktree,
    retired_sandbox,
    startup_ready::{self, proof},
    store_errors::every_store_error,
};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_commands::ApplyError as CommandError,
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
    agent_worker_transaction::{
        pending_adoption::selection::{AdoptionStore, Selection},
        publication_apply::{error::first_message_failure, rules::*, *},
        publication_history::AttemptHistory,
        publication_receipt::PublicationReceipt,
        retry_audit::RetryAudits,
    },
    notice_publication::{AgentNoticeBefore, NoticePublication, NoticePublicationSink},
    sandbox_storage::{agent_records::agent_document, event_append::EventAppendError},
    work_publication::FenceError,
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    agent_io::CommandLedgerError,
    store::{
        AgentWorkMutation, AgentWorkPublicationLineage, AgentWorkPublicationParents,
        PreparedAgentOpenContext, SandboxStoreError,
    },
    Agent, AgentCleanupDebt, AgentLogCheckpoint, AgentLogEntry, AgentLogKind, AgentStopReason,
    AgentWorkLease,
};
use mongodb::{
    bson::{doc, Document},
    error::UNKNOWN_TRANSACTION_COMMIT_RESULT,
    ClientSession,
};
use std::sync::Mutex;

/// The commands of a Stop without a runtime receipt, in the order of its transaction.
const ORDER: [&str; 8] = [
    "find agents",
    "find worktrees",
    "update owners",
    "find sandboxes",
    "update sandboxes",
    "update agents",
    "insert agent_log",
    "insert sandbox_events",
];

const STEPS: PublicationSteps<HistoryLog, ()> = PublicationSteps {
    readers: LINEAGE,
    sandbox_fields: |_| unreachable!("no Sandbox signs in here"),
    prepared_rows: "prepared",
    hold_obligation: |log, sandbox, session| {
        Box::pin(async move {
            let rows = log.logs().client.database("peer_fixture");
            let rows = rows.collection::<Document>("holds");
            let held = rows.update_one(doc! {"_id": sandbox.as_str()}, doc! {"$inc": {"n": 1}});
            Ok(held.session(session).await?.matched_count == 1)
        })
    },
    fence_authority: |log, source, session| {
        Box::pin(async move {
            let rows = log.logs().client.database("peer_fixture");
            let rows = rows.collection::<Document>("owners");
            let id = source.mutation.agent.id.as_str();
            let fenced = rows.update_one(doc! {"_id": id}, doc! {"$inc": {"n": 1}});
            let fenced = fenced.session(session).await?;
            if fenced.matched_count == 1 {
                Ok(())
            } else {
                Err(FenceError::Domain(SandboxStoreError::AuthorityEnded))
            }
        })
    },
    prepared_revision: |log, agent, _, session| {
        Box::pin(async move {
            let rows = log.logs().client.database("peer_fixture");
            let rows = rows.collection::<Document>("prepared");
            let row = rows.find_one(doc! {"_id": agent.id.as_str()});
            let row = row.session(session).await;
            let row = row.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            Ok(row.map(|_| 3))
        })
    },
    settle_budget,
    stop_parts: |_| None,
    record_saved: |_, _, _| unreachable!("no Sandbox signs in here"),
    settle_first_message: |_, _, _| unreachable!("no turn is interrupted here"),
    append_event,
};

/// A Stop that Layer 2 accepts with its Sandbox, by the holder of a live work lease.
fn stop() -> (Agent, AgentWorkMutation) {
    let (mut current, mut mutation) = retired_sandbox::stop(AgentStopReason::Owner);
    current.conversation.last_seq = 2;
    mutation.agent.conversation.last_seq = 3;
    current.work.lease = Some(work_lease(&mutation.holder, mutation.fence));
    (current, mutation)
}

fn work_lease(holder: &str, fence: u64) -> AgentWorkLease {
    AgentWorkLease {
        holder: holder.into(),
        fence,
        expires_at: "2100-01-01T00:00:00Z".into(),
    }
}

fn step(mutation: &AgentWorkMutation) -> WorkStep<'_> {
    WorkStep {
        mutation,
        prepared: None,
        repeated_marker: None,
        rebuild_parents: None,
        skill_result: None,
        adoption: None,
        adoption_not_selected: false,
        observed_connection: None,
    }
}

/// The two entries that the Agent of this Stop has written.
fn history(current: &Agent) -> Vec<AgentLogEntry> {
    let kinds = [
        AgentLogKind::Created {
            workspace_id: current.workspace_id.clone(),
            worktree_id: current.creation_worktree_id().clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "conversation".into(),
            runtime_generation: current.conversation.runtime_generation.unwrap(),
        },
    ];
    let entry = |(seq, kind)| AgentLogEntry {
        agent_id: current.id.clone(),
        seq,
        appended_at: current.created_at.clone(),
        kind,
    };
    (1..).zip(kinds).map(entry).collect()
}

fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = stop().0;
    let revision = row.get_i64("revision");
    agent.revision = revision.map_err(|_| SandboxStoreError::Corrupt("agent".into()))? as u64;
    Ok(agent)
}

fn no_rows() -> Document {
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": "peer_fixture.rows", "firstBatch": []}}
}

fn missed() -> Document {
    doc! {"ok": 1, "n": 0, "nModified": 0}
}

fn failed() -> Document {
    doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "fixture"}
}

struct Attempt {
    answer: Result<PublicationReceipt, PublicationError>,
    sent: Vec<String>,
}

/// The stored row of an Agent, with its operation beside the record.
fn agent_row(agent: &Agent) -> Document {
    let mut row = agent_document(agent).unwrap();
    let lease = agent.operation_lease().unwrap();
    row.insert("op_lease", record_bson(lease).unwrap());
    row
}

/// What the peer stores before a step: the Agent with its entries, and how the Agent is read.
struct Stored {
    agent: Agent,
    entries: Vec<AgentLogEntry>,
    read: fn(&Document) -> Result<Agent, SandboxStoreError>,
}

/// Apply this step of a Stop. The peer answers these commands by itself.
async fn attempt(work: WorkStep<'_>, own: Vec<(&'static str, Document)>) -> Attempt {
    let agent = stop().0;
    let entries = history(&agent);
    let read = read_agent;
    attempt_on(
        Stored {
            agent,
            entries,
            read,
        },
        work,
        own,
    )
    .await
}

/// Apply this step to what is stored. The peer answers these commands by itself.
async fn attempt_on(
    stored: Stored,
    work: WorkStep<'_>,
    own: Vec<(&'static str, Document)>,
) -> Attempt {
    attempt_noticed(stored, work, own, None).await
}

/// The same with a taker of its notices.
async fn attempt_noticed(
    stored: Stored,
    work: WorkStep<'_>,
    own: Vec<(&'static str, Document)>,
    notices: Option<&dyn NoticePublicationSink>,
) -> Attempt {
    let (current, entries) = (stored.agent, stored.entries);
    let checkpoint = AgentLogCheckpoint::from_entries(&current, &entries).unwrap();
    assert!(checkpoint.valid, "the log belongs to its Agent");
    let rows = [
        ("find agents", agent_row(&current)),
        (
            "find worktrees",
            worktree_document(&worktree(&current, "")).unwrap(),
        ),
        ("find sandboxes", retired_sandbox::row("retiring", 7)),
        ("find prepared", doc! {"_id": "prepared"}),
    ];
    let peer = Peer::start(move |command| {
        let name = steps(std::slice::from_ref(command)).remove(0);
        if let Some((_, answer)) = own.iter().find(|(own, _)| *own == name) {
            return Some(answer.clone());
        }
        let (_, row) = rows.iter().find(|(stored, _)| *stored == name)?;
        found(command, vec![row.clone()])
    })
    .await;
    let log = HistoryLog::new(&peer, Ok(entries));
    let core = peer.store();
    let store = PublishingStore {
        adoption: AdoptionStore {
            log: log.logs(),
            core: &core,
            enabled: false,
            read_agent: stored.read,
            read_sandbox: retired_sandbox::read_sandbox,
        },
        steps: &STEPS,
        single_marker: false,
        bounded_retries: false,
        missing_runtime_stop: false,
        audits: &RetryAudits::default(),
        notices,
    };
    let mut session = peer.client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let mut history = AttemptHistory::default();
    let answer = apply_publication(&store, &work, &mut history, scope).await;
    let sent = peer.sent();
    if let Some(first) = sent.first() {
        let txn = first.get("txnNumber").expect("the transaction number");
        for command in &sent {
            assert_eq!(command.get_document("lsid").unwrap(), session.id());
            assert_eq!(command.get("txnNumber"), Some(txn));
            assert!(!command.get_bool("autocommit").unwrap());
        }
    }
    Attempt {
        answer,
        sent: steps(&sent),
    }
}

fn refusal(answer: Result<PublicationReceipt, PublicationError>) -> String {
    match answer {
        Ok(_) => "published".into(),
        Err(PublicationError::Domain(error)) => format!("{error:?}"),
        Err(PublicationError::Driver(_)) => "driver".into(),
        Err(PublicationError::PreparedIneligible) => "ineligible".into(),
        Err(PublicationError::StaleProposal) => "stale".into(),
        Err(PublicationError::StagePending(_)) => "stage".into(),
        Err(PublicationError::PendingReplayed) => "replayed".into(),
    }
}

#[test]
fn every_step_of_a_publication_has_its_answer() {
    use RebuildStep::{Hold, Publish, Stale};
    for (revision, held, expected) in [
        (4, None, Hold),
        (4, Some(true), Publish),
        (4, Some(false), Stale),
        (5, None, Stale),
        (5, Some(true), Stale),
        (5, Some(false), Stale),
    ] {
        assert_eq!(rebuild_step(revision, 4, held), expected);
    }
    for (staged, unselected, expected) in [
        (true, true, None),
        (true, false, None),
        (false, true, Some(None)),
        (false, false, Some(Some(7))),
    ] {
        assert_eq!(adoption_offer(staged, unselected, Some(7)), expected);
    }
    assert_eq!(adoption_offer::<u8>(false, false, None), Some(None));
    for (held, expected) in [
        (None, ObligationStep::Hold),
        (Some(true), ObligationStep::Publish),
        (Some(false), ObligationStep::Refuse),
    ] {
        assert_eq!(obligation_step(true, held), expected);
        assert_eq!(obligation_step(false, held), ObligationStep::Publish);
    }
    let log = |entries, last, head| PriorLog {
        entries,
        last,
        head,
    };
    let proved = |last, scanned| {
        Some(ProvedLog {
            entries: 9,
            last,
            scanned,
        })
    };
    for (recorded, history, expected) in [
        (Some(Some(3)), None, log(6, Some(3), Some(3))),
        (Some(None), None, log(6, None, None)),
        (None, proved(Some(4), Some(5)), log(9, Some(4), Some(4))),
        (None, proved(None, Some(5)), log(9, None, Some(5))),
        (None, proved(None, None), log(9, None, None)),
        (None, None, log(6, None, None)),
    ] {
        assert_eq!(prior_log(6, recorded, history), expected);
    }
    for without_receipt in [true, false] {
        let prepared = publication_check(Some(5), without_receipt);
        assert_eq!(prepared, PublicationCheck::Prepared(5));
    }
    let alone = |without_receipt| publication_check(None::<u8>, without_receipt);
    assert_eq!(alone(true), PublicationCheck::WithSandbox);
    assert_eq!(alone(false), PublicationCheck::Ordinary);
}

fn debt(operation: &str) -> AgentCleanupDebt {
    AgentCleanupDebt::open(operation.into(), "a".repeat(64))
}

#[test]
fn only_a_new_debt_needs_its_sandbox() {
    let owing = |debts: &[&str]| {
        let mut agent = stop().0;
        agent.work.cleanup_debt = debts.iter().map(|operation| debt(operation)).collect();
        agent
    };
    for (previous, next, adds) in [
        (&[][..], &[][..], false),
        (&[], &["open"], true),
        (&["open"], &["open"], false),
        (&["open"], &[], false),
        (&["open"], &["open", "close"], true),
        (&["open"], &["close"], true),
        (&["open", "close"], &["close", "open"], false),
    ] {
        assert_eq!(
            adds_obligation(&owing(previous), &owing(next)),
            adds,
            "{next:?}"
        );
    }
    let mut changed = owing(&["open"]);
    changed.work.cleanup_debt[0].request_sha256 = "b".repeat(64);
    assert!(adds_obligation(&owing(&["open"]), &changed));
}

#[test]
fn an_unknown_hold_is_unavailable() {
    let unknown = hold_failure(driver_error(112, &[UNKNOWN_TRANSACTION_COMMIT_RESULT]));
    assert!(matches!(
        unknown,
        PublicationError::Domain(SandboxStoreError::Unavailable(text)) if text.contains("synthetic")
    ));
    for labels in [&[][..], &["TransientTransactionError"]] {
        let PublicationError::Driver(error) = hold_failure(driver_error(112, labels)) else {
            panic!("a known result keeps its driver error")
        };
        for label in labels {
            assert!(error.contains_label(label));
        }
    }
}

#[tokio::test]
async fn each_selection_keeps_its_name() {
    assert!(selection_end(Selection::Ordinary).is_ok());
    let replayed = selection_end(Selection::Replayed);
    assert!(matches!(replayed, Err(PublicationError::PendingReplayed)));
    let staged = source(&leased()).await;
    let place: *const _ = &*staged;
    let Err(PublicationError::StagePending(kept)) = selection_end(Selection::Stage(staged)) else {
        panic!("a selected source ends the transaction")
    };
    assert!(std::ptr::eq(place, &*kept), "the same source is handed on");
}

#[test]
fn each_error_keeps_its_category() {
    let driver = || driver_error(91, &["fixture"]);
    let kept = |error: PublicationError| match error {
        PublicationError::Driver(error) => error.contains_label("fixture"),
        _ => false,
    };
    assert!(kept(ApplyError::Driver(driver()).into()));
    assert!(kept(EventAppendError::Driver(driver()).into()));
    assert!(kept(TransactionLogError::Driver(driver()).into()));
    assert!(kept(FenceError::Driver(driver()).into()));
    assert!(kept(first_message_failure(CommandError::Driver(driver()))));
    for (name, error) in every_store_error() {
        let same = |found: PublicationError| {
            assert!(
                matches!(found, PublicationError::Domain(found) if found == error),
                "{name}"
            );
        };
        same(ApplyError::Domain(error.clone()).into());
        same(EventAppendError::Domain(error.clone()).into());
        same(TransactionLogError::Domain(error.clone()).into());
        same(FenceError::Domain(error.clone()).into());
    }
    for error in [
        ApplyError::AgentDuplicate.into(),
        first_message_failure(CommandError::Domain(CommandLedgerError::Invalid)),
    ] {
        assert!(matches!(
            error,
            PublicationError::Domain(SandboxStoreError::Conflict)
        ));
    }
}

#[tokio::test]
async fn a_work_step_writes_in_its_order() {
    let (_, mutation) = stop();
    let published = attempt(step(&mutation), vec![]).await;
    assert_eq!(published.sent, ORDER);
    let receipt = published.answer.ok().expect("the Stop is published");
    assert_eq!(receipt.agent, mutation.agent);
    assert!(receipt.segmented.is_none() && receipt.worktree.is_none());
    assert!(receipt.sign_in_sandbox.is_none() && !receipt.retirement_woken);
    let [entry] = receipt.logs.as_slice() else {
        panic!("{:?}", receipt.logs)
    };
    assert_eq!((entry.seq, &entry.kind), (3, &mutation.agent_logs[0]));
    let event = receipt.event.unwrap();
    assert_eq!(Some(event.kind), mutation.sandbox_event);
    assert_eq!(event.appended_at, mutation.appended_at);

    // Layer 2 refuses a Stop that names no event, before the Sandbox is written.
    let mut silent = mutation;
    silent.sandbox_event = None;
    let refused = attempt(step(&silent), vec![]).await;
    assert_eq!(refused.sent, ORDER[..4]);
    assert_eq!(refusal(refused.answer), "Conflict");
}

/// What one notice names.
struct Notice {
    before: AgentNoticeBefore,
    after: Agent,
    entries: Vec<AgentLogEntry>,
}

/// Writes each notice in the session that it is given, and keeps what it names.
#[derive(Default)]
struct Notices(Mutex<Vec<Notice>>);

impl NoticePublicationSink for Notices {
    fn stage<'a>(
        &'a self,
        session: &'a mut ClientSession,
        publication: NoticePublication<'a>,
    ) -> BoxFuture<'a, mongodb::error::Result<()>> {
        let NoticePublication::AgentLogs {
            before,
            after,
            new_entries,
        } = publication
        else {
            panic!("a work step publishes the log of its Agent")
        };
        self.0.lock().unwrap().push(Notice {
            before,
            after: after.clone(),
            entries: new_entries.to_vec(),
        });
        Box::pin(async move {
            let rows = session.client().database("peer_fixture");
            let rows = rows.collection::<Document>("notices");
            let staged = rows.insert_one(doc! {"_id": "notice"}).session(session);
            staged.await.map(|_| ())
        })
    }
}

#[tokio::test]
async fn a_publication_stages_its_notice_in_its_own_transaction() {
    const NOTICE: &str = "insert notices";
    let (current, mutation) = stop();
    let stored = || Stored {
        agent: current.clone(),
        entries: history(&current),
        read: read_agent,
    };
    let notices = Notices::default();
    let published = attempt_noticed(stored(), step(&mutation), vec![], Some(&notices)).await;
    // Behind the log and before the event, on the session of every other command.
    assert_eq!(
        published.sent,
        [&ORDER[..7], &[NOTICE], &ORDER[7..]].concat()
    );
    let receipt = published.answer.ok().expect("the Stop is published");
    let staged = notices.0.into_inner().unwrap();
    let [notice] = staged.as_slice() else {
        panic!("{} notices", staged.len())
    };
    let before = &notice.before;
    assert_eq!((&before.id, &before.owner), (&current.id, &current.owner));
    assert_eq!(before.status, current.status);
    assert_ne!(before.status, notice.after.status);
    assert!(notice.after == receipt.agent && notice.entries == receipt.logs);

    // Without the notice the publication does not stand either.
    let notices = Notices::default();
    let own = vec![(NOTICE, failed())];
    let refused = attempt_noticed(stored(), step(&mutation), own, Some(&notices)).await;
    assert_eq!(refusal(refused.answer), "driver");
    assert_eq!(refused.sent, [&ORDER[..7], &[NOTICE]].concat());
}

#[tokio::test]
async fn a_repeated_close_writes_neither_an_entry_nor_an_event() {
    let (mut agent, entries) = stopping();
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    agent.work.lease = Some(work_lease("member", 3));
    let read = LINEAGE.agent;
    // The step is planned from the Agent as its worker read it.
    let agent = read(&agent_row(&agent)).unwrap();
    let mutation = repeated_failure(&agent, &entries[1]);
    let marker = entries[1].clone();
    let mut work = step(&mutation);
    work.repeated_marker = Some(&marker);
    let published = attempt_on(
        Stored {
            agent,
            entries,
            read,
        },
        work,
        vec![],
    )
    .await;
    // No Sandbox proves anything here, so none is read.
    let expected = [ORDER[0], ORDER[1], ORDER[2], ORDER[5]];
    let sent = published.sent;
    let receipt = published.answer.map_err(|error| refusal(Err(error)));
    let receipt = receipt.unwrap_or_else(|error| panic!("{error} after {sent:?}"));
    assert_eq!(sent, expected);
    assert!(receipt.logs.is_empty() && receipt.event.is_none() && receipt.worktree.is_none());
    assert_eq!(receipt.agent.work, mutation.agent.work);
}

#[tokio::test]
async fn a_publication_ends_at_its_first_refusal() {
    let (_, mutation) = stop();
    for (at, reply, expected) in [
        (0, failed(), "driver"),
        (1, failed(), "driver"),
        (2, failed(), "driver"),
        (2, missed(), "AuthorityEnded"),
        (3, failed(), "driver"),
        (4, missed(), "Conflict"),
        (5, missed(), "Conflict"),
        (6, failed(), "driver"),
        (7, failed(), "driver"),
    ] {
        let refused = attempt(step(&mutation), vec![(ORDER[at], reply)]).await;
        assert_eq!(refusal(refused.answer), expected, "{}", ORDER[at]);
        assert_eq!(refused.sent, ORDER[..=at]);
    }
}

#[tokio::test]
async fn a_step_needs_its_stored_agent_and_worktree() {
    let (_, mutation) = stop();
    for at in [0, 1] {
        let refused = attempt(step(&mutation), vec![(ORDER[at], no_rows())]).await;
        assert_eq!(refusal(refused.answer), "NotFound");
        assert_eq!(refused.sent, ORDER[..=at]);
    }
}

#[tokio::test]
async fn a_rebuilt_step_needs_its_agent_revision() {
    let (_, mut mutation) = stop();
    mutation.expected_agent_revision += 1;
    let parents = AgentWorkPublicationParents {
        sandbox_revision: 1,
        workspace_revision: 2,
        worktree_revision: 3,
        lineage: AgentWorkPublicationLineage::Authorized,
    };
    let rebuilt = WorkStep {
        rebuild_parents: Some(&parents),
        ..step(&mutation)
    };
    let refused = attempt(rebuilt, vec![]).await;
    assert_eq!(refusal(refused.answer), "stale");
    assert_eq!(refused.sent, ORDER[..2]);
}

#[tokio::test]
async fn a_new_debt_is_published_only_with_its_sandbox() {
    let (_, mut mutation) = stop();
    mutation.agent.work.cleanup_debt.push(debt("open"));
    let refused = attempt(step(&mutation), vec![("update holds", missed())]).await;
    assert_eq!(refusal(refused.answer), "Conflict");
    assert_eq!(
        refused.sent,
        ["find agents", "find worktrees", "update holds"]
    );
    // With its Sandbox held, the step goes on to its owner.
    let ended = vec![("update owners", missed())];
    let held = attempt(step(&mutation), ended).await;
    assert_eq!(refusal(held.answer), "AuthorityEnded");
    assert_eq!(held.sent[2..], ["update holds", "update owners"]);
}

#[tokio::test]
async fn an_observed_open_needs_its_preparation() {
    let (_, mutation) = stop();
    let claim = startup_ready::claim();
    let observed = PreparedAgentOpenContext {
        sandbox: claim.sandbox.clone(),
        workspace: claim.workspace.clone(),
        worktree: claim.worktree.clone(),
    };
    let proof = proof(&claim);
    let opened = WorkStep {
        prepared: Some((&observed, &proof)),
        ..step(&mutation)
    };
    let refused = attempt(opened, vec![("find prepared", no_rows())]).await;
    assert_eq!(refusal(refused.answer), "ineligible");
    let reads = [
        "find agents",
        "find worktrees",
        "update owners",
        "find prepared",
    ];
    assert_eq!(refused.sent, reads);
}
