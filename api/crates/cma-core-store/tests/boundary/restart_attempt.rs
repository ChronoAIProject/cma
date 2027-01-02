//! One transaction that admits a Restart or answers a repeated request, with real Agents and a played server.
use super::{
    control_parents::READERS,
    credit_check::{funded, judged, preflight, standing, CHECKED},
    history_log::HistoryLog,
    inspection_settlement::driver_error,
    mongo_peer::{found, Peer},
    owner_stop::{insert, inserted, missed, refused, settle_budget, update, Own},
    restart_admission::{lineage, repeated, RECEIPTS},
    restart_plan::{later_runtime, owner_stop, rollback_stop, sent as messaged, Case},
    stop_evidence::{parts, Receipt},
    store_errors::every_store_error,
};
use cma_core_store::{
    agent_commands,
    agent_control_lineage::snapshot::{ControlSnapshot, LineageReaders},
    agent_control_transaction::{
        restart_admission::attempt::{rules::*, *},
        ApplyError,
    },
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
    agent_restart_work::receipt_key,
    credit_standing::{CheckParentCredit, ParentCredit},
    sandbox_storage::agent_operation::hydrate,
    work_publication::FenceError,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        agent_io::CommandLedgerError,
        store::{AgentControlStoreError, AgentRestartRequest, SandboxStoreError},
        Agent, AgentStatus,
    },
    SandboxId, WorkspaceId,
};
use mongodb::{
    bson::{deserialize_from_document, doc, Document, Timestamp},
    error::{
        Error, ErrorKind, WriteError, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The time of every answer.
const TIME: Timestamp = Timestamp {
    time: 9,
    increment: 1,
};
const ABORTED: &str = "abortTransaction";
const COMMITTED: &str = "commitTransaction";
const LANES: &str = "find agent_command_orders";

/// The parents in the order of their reads.
const READS: [&str; 4] = [
    "find agents",
    "find worktrees",
    "find workspaces",
    "find sandboxes",
];
/// Every write of an admission without a log entry before its acceptance, in the order of sending.
const WRITES: [&str; 8] = [
    "insert claims",
    "insert counts",
    "update agents",
    "insert messages",
    "update worktrees",
    "update workspaces",
    "update sandboxes",
    "update agents",
];

fn live<'a, const LIVE: u64>(
    store: &'a HistoryLog,
    sandbox: &'a SandboxId,
    workspace: &'a WorkspaceId,
    scope: &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<u64, TransactionLogError>> {
    let counted = doc! {"sandbox": sandbox.as_str(), "workspace": workspace.as_str()};
    let counted = insert(store, "counts", counted, scope.session());
    Box::pin(async {
        let counted = counted.await.map_err(TransactionLogError::Driver);
        counted.map(|()| LIVE)
    })
}

/// Read an Agent with the fence and the lease of its row, as the application does.
fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = (READERS.agent)(row)?;
    hydrate(row, &mut agent)?;
    Ok(agent)
}

const STEPS: AdmissionSteps<HistoryLog, Receipt> = AdmissionSteps {
    readers: LineageReaders {
        agent: read_agent,
        ..READERS
    },
    receipts: RECEIPTS,
    stop_parts: parts,
    fence_work: |store, session| {
        let fenced = insert(store, "claims", doc! {}, session);
        Box::pin(async { fenced.await.map_err(FenceError::Driver) })
    },
    live_agents: live::<1>,
    settle_budget,
    settle_first_message: |store, (agent, _), session| {
        let settled = doc! {"_id": agent.id.as_str()};
        let settled = insert(store, "messages", settled, session);
        Box::pin(async { settled.await.map_err(agent_commands::ApplyError::Driver) })
    },
};

fn step(command: &Document) -> String {
    let (name, rows) = command.iter().next().unwrap();
    match rows.as_str() {
        Some(rows) => format!("{name} {rows}"),
        None => name.clone(),
    }
}

/// Every write and the end of the transaction, in the order of sending.
fn writes(sent: &[Document]) -> Vec<String> {
    let names = sent.iter().map(step);
    names.filter(|name| !name.starts_with("find")).collect()
}

fn done() -> Document {
    doc! {"ok": 1}
}

fn labelled(label: &str, text: &str) -> Document {
    let mut reply = refused(text);
    reply.insert("errorLabels", vec![label]);
    reply
}

fn transient() -> Document {
    labelled(TRANSIENT_TRANSACTION_ERROR, "run it again")
}

fn unknown() -> Document {
    labelled(UNKNOWN_TRANSACTION_COMMIT_RESULT, "no answer")
}

/// What the played server stores and how it ends the transaction.
struct Server {
    parents: [(&'static str, Document); 4],
    acceptance: Option<Document>,
    lane: Option<Document>,
    own: Own,
    commit: Document,
    time: Option<Timestamp>,
    check_credit: CheckParentCredit<HistoryLog>,
}

impl Server {
    fn new(stored: &ControlSnapshot) -> Self {
        let mut parents = lineage(stored);
        // The write of an Agent reads the version of its stored row.
        let agent = &mut parents[0].1;
        agent.insert("document_schema_version", 1_i64);
        if stored.agent.status == AgentStatus::Stopped {
            // The end of a Stop names its operation, so its lease is no longer open.
            let lease = agent.get_document("op_lease").unwrap();
            let settled = doc! {
                "operation_id": lease.get_str("op_id").unwrap(),
                "op_fence": lease.get_i64("op_fence").unwrap(),
                "observation_generation": i64::try_from(stored.agent.revision).unwrap(),
            };
            agent.insert("agent_settled_operation", settled);
        }
        Self {
            parents,
            acceptance: None,
            lane: None,
            own: None,
            commit: done(),
            time: Some(TIME),
            check_credit: funded,
        }
    }

    /// Run one transaction of this request, and name every command.
    async fn run(
        self,
        steps: &AdmissionSteps<HistoryLog, Receipt>,
        request: &AgentRestartRequest,
    ) -> (Ended, Vec<Document>) {
        let seen = AtomicUsize::new(0);
        let (preflight, check) = (preflight(), self.check_credit);
        let peer = Peer::start(move |command| {
            let name = step(command);
            let mut reply = if let Ok(rows) = command.get_str("find") {
                let parent = self.parents.iter().find(|(parent, _)| *parent == rows);
                let row = match parent {
                    Some((_, row)) => Some(row),
                    None if name == LANES => self.lane.as_ref(),
                    None => self.acceptance.as_ref(),
                };
                found(command, row.into_iter().cloned().collect())?
            } else if name == COMMITTED {
                self.commit.clone()
            } else {
                doc! {"ok": 1, "n": 1, "nModified": 1}
            };
            if let Some((own, before, answer)) = &self.own {
                if *own == name && seen.fetch_add(1, Ordering::SeqCst) == *before {
                    reply = answer.clone();
                }
            }
            if let Some(time) = self.time {
                reply.insert("operationTime", time);
            }
            Some(reply)
        })
        .await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let mut session = peer.client.start_session().await.unwrap();
        let credit = ParentCredit {
            preflight: Some(&preflight),
            check,
        };
        let ended = attempt((log.logs(), &core), steps, request, credit, &mut session).await;
        (ended, peer.sent())
    }
}

type Ended = Result<AdmissionAttempt, AgentControlStoreError>;

async fn run(case: &Case, own: Own, commit: Document) -> (Ended, Vec<Document>) {
    let server = Server {
        own,
        commit,
        ..Server::new(&case.current)
    };
    server.run(&STEPS, &case.request).await
}

fn accepted(ended: Ended) -> Accepted {
    match ended {
        Ok(AdmissionAttempt::Accepted(accepted)) => *accepted,
        Ok(_) => panic!("the admission has no answer"),
        Err(error) => panic!("the Restart is not admitted: {error}"),
    }
}

fn error(ended: Ended) -> AgentControlStoreError {
    match ended {
        Err(error) => error,
        Ok(_) => panic!("the Restart is not refused"),
    }
}

fn unavailable(ended: Ended) -> String {
    match error(ended) {
        AgentControlStoreError::Unavailable(detail) => detail,
        other => panic!("another refusal: {other:?}"),
    }
}

/// The first writes of an admission, and then the end of its transaction.
fn stopped(writes: usize) -> Vec<&'static str> {
    let mut expected = WRITES[..writes].to_vec();
    expected.push(ABORTED);
    expected
}

#[tokio::test]
async fn a_new_restart_is_admitted_in_one_transaction() {
    for (name, case) in [
        ("owner stop", owner_stop()),
        ("rollback stop", rollback_stop()),
        ("later runtime", later_runtime()),
    ] {
        let (next, acceptance, _) = case.planned(None).unwrap();
        let (ended, sent) = run(&case, None, done()).await;
        let names: Vec<_> = sent.iter().map(step).collect();
        assert!(ended.is_ok(), "{name}: {:?} after {names:?}", ended.err());
        let (answer, wake) = accepted(ended);
        assert!(answer == acceptance && wake.as_ref() == Some(&next.sandbox_id));

        assert_eq!(names[..4], READS);
        let (receipt, read) = (&sent[4], names[4].strip_prefix("find ").unwrap());
        let key = receipt_key(&case.request.claim);
        assert_eq!(receipt.get_document("filter").unwrap()["_id"], key.into());
        assert_eq!(names[5], LANES);
        assert_eq!(names[6..14], WRITES);
        assert_eq!(names[14..], [format!("insert {read}"), COMMITTED.into()]);

        let id = next.id.as_str();
        let counted = doc! {
            "sandbox": next.sandbox_id.as_str(), "workspace": next.workspace_id.as_str(),
        };
        for (name, value) in counted {
            assert_eq!(inserted(&sent[7])[&name], value);
        }
        let (filter, change) = update(&sent[8]);
        assert!(filter.to_string().contains(id) && !change.contains_key("$unset"));
        assert_eq!(
            change["$set"].as_document().unwrap()["status"],
            "restarting".into()
        );
        assert_eq!(inserted(&sent[9])["_id"], id.into());
        let marker = acceptance.operation_id.as_str().into();
        for parent in &sent[10..13] {
            let change = update(parent).1.get_document("$set").unwrap();
            assert_eq!(change.values().collect::<Vec<_>>(), [&marker]);
        }
        let (_, change) = update(&sent[13]);
        assert!(
            change.contains_key("$unset"),
            "the proofs are consumed last"
        );
    }
}

#[tokio::test]
async fn a_stored_acceptance_is_answered_without_a_write() {
    let (_, receipt, stored, acceptance) = repeated();
    let request = owner_stop().request;
    let server = |commit| Server {
        acceptance: Some(receipt.clone()),
        commit,
        ..Server::new(&stored)
    };
    let (ended, sent) = server(done()).run(&STEPS, &request).await;
    let (answer, wake) = accepted(ended);
    assert!(answer == acceptance && wake.as_ref() == Some(&stored.agent.sandbox_id));
    assert_eq!(writes(&sent), [COMMITTED]);
    assert_eq!(sent.len(), 6);
    // Nothing was written, so a commit without an answer is no reason to read back.
    for commit in [unknown(), transient()] {
        let (ended, _) = server(commit).run(&STEPS, &request).await;
        assert!(matches!(ended, Ok(AdmissionAttempt::Again)));
    }
    let (ended, _) = server(refused("no commit")).run(&STEPS, &request).await;
    assert!(unavailable(ended).contains("no commit"));
    // An acceptance that cannot belong to this Agent is refused, and no second one is written.
    let server = Server {
        acceptance: Some(receipt.clone()),
        ..Server::new(&owner_stop().current)
    };
    let (ended, sent) = server.run(&STEPS, &request).await;
    assert!(matches!(error(ended), AgentControlStoreError::Corrupt(_)));
    assert_eq!(writes(&sent), stopped(0));
}

#[tokio::test]
async fn a_commit_decides_what_happens_next() {
    let case = owner_stop();
    let (ended, _) = run(&case, None, transient()).await;
    assert!(matches!(ended, Ok(AdmissionAttempt::Again)));
    let (ended, _) = run(&case, None, refused("no commit")).await;
    assert!(unavailable(ended).contains("no commit"));
    let (ended, sent) = run(&case, None, unknown()).await;
    let Ok(AdmissionAttempt::Unconfirmed(unconfirmed)) = ended else {
        panic!("another answer");
    };
    let (_, acceptance, _) = case.planned(None).unwrap();
    assert!(unconfirmed.proposed == acceptance && unconfirmed.publication.is_none());
    assert_eq!(unconfirmed.at, TIME);
    assert!(!writes(&sent).contains(&ABORTED.to_owned()));
    // Without a time of the server nothing can be read back.
    let server = Server {
        commit: unknown(),
        time: None,
        ..Server::new(&case.current)
    };
    let (ended, _) = server.run(&STEPS, &case.request).await;
    let detail = unavailable(ended);
    assert!(detail.starts_with("agent control commit remained unknown"));
    assert!(detail.contains("no answer"), "{detail}");
}

#[tokio::test]
async fn a_refused_step_ends_the_transaction_at_its_place() {
    let case = owner_stop();
    for (index, name) in WRITES.into_iter().enumerate() {
        let before = WRITES[..index].iter().filter(|other| **other == name);
        let before = before.count();
        for (answer, again) in [(refused("no write"), false), (transient(), true)] {
            let (ended, sent) = run(&case, Some((name, before, answer)), done()).await;
            if again {
                assert!(matches!(ended, Ok(AdmissionAttempt::Again)), "{index}");
            } else {
                assert!(unavailable(ended).contains("no write"), "{index}");
            }
            assert_eq!(writes(&sent), stopped(index + 1), "{index}");
        }
    }
    for index in [2, 4, 5, 6, 7] {
        let before = usize::from(index == 7);
        let (ended, sent) = run(&case, Some((WRITES[index], before, missed())), done()).await;
        assert!(
            matches!(error(ended), AgentControlStoreError::Conflict),
            "{index}"
        );
        assert_eq!(writes(&sent), stopped(index + 1), "{index}");
    }
    for name in [&READS[..], &[LANES]].concat() {
        let (ended, sent) = run(&case, Some((name, 0, refused("no read"))), done()).await;
        assert!(unavailable(ended).contains("no read"), "{name}");
        assert_eq!(writes(&sent), stopped(0), "{name}");
        let (ended, _) = run(&case, Some((name, 0, transient())), done()).await;
        assert!(matches!(ended, Ok(AdmissionAttempt::Again)), "{name}");
    }
}

#[tokio::test]
async fn another_acceptance_under_the_key_is_looked_up_again() {
    let case = owner_stop();
    let (_, sent) = run(&case, None, done()).await;
    let name: &'static str = Box::leak(step(&sent[14]).into_boxed_str());
    let taken = doc! {
        "ok": 1, "n": 0,
        "writeErrors": [{"index": 0, "code": 11_000, "errmsg": "duplicate key"}],
    };
    let (ended, sent) = run(&case, Some((name, 0, taken)), done()).await;
    assert!(matches!(ended, Ok(AdmissionAttempt::Again)));
    assert_eq!(writes(&sent).last().unwrap(), ABORTED);
}

#[tokio::test]
async fn a_transaction_that_cannot_start_writes_nothing() {
    let case = owner_stop();
    let preflight = preflight();
    let credit = ParentCredit {
        preflight: Some(&preflight),
        check: funded,
    };
    let peer = Peer::start(|_| None).await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let mut session = peer.client.start_session().await.unwrap();
    // The first transaction of this session is still open.
    TransactionScope::start(&mut session).await.unwrap();
    let ended = attempt(
        (log.logs(), &core),
        &STEPS,
        &case.request,
        credit,
        &mut session,
    )
    .await;
    unavailable(ended);
    assert!(peer.sent().is_empty());
    for (labels, expected) in [(&[][..], false), (&[TRANSIENT_TRANSACTION_ERROR][..], true)] {
        let Refused::Driver {
            transient, taken, ..
        } = unstarted(driver_error(11_000, labels))
        else {
            panic!("another refusal");
        };
        assert_eq!((transient, taken), (expected, false));
    }
}

/// The error of an insert under a key that is already there.
fn taken() -> Error {
    let write = doc! {"code": 11_000, "codeName": "DuplicateKey", "errmsg": "synthetic"};
    let write: WriteError = deserialize_from_document(write).unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteError(write)))
}

#[test]
fn every_refusal_has_its_step() {
    let step = refused_step(refusal(ApplyError::Domain(
        AgentControlStoreError::Conflict,
    )));
    assert!(matches!(
        step,
        RefusedStep::Refuse(AgentControlStoreError::Conflict)
    ));
    let transient = TRANSIENT_TRANSACTION_ERROR;
    let unknown = UNKNOWN_TRANSACTION_COMMIT_RESULT;
    for (error, expected) in [
        (driver_error(91, &[]), (false, false)),
        (driver_error(91, &[unknown]), (false, false)),
        (driver_error(91, &[unknown, transient]), (false, false)),
        (driver_error(91, &[transient]), (true, false)),
        (taken(), (false, true)),
    ] {
        let text = error.to_string();
        let refused = refusal(ApplyError::Driver(error));
        let Refused::Driver {
            transient, taken, ..
        } = &refused
        else {
            panic!("a driver error became a refusal");
        };
        assert_eq!((*transient, *taken), expected, "{text}");
        match refused_step(refused) {
            RefusedStep::Again => assert!(expected.0 || expected.1, "{text}"),
            RefusedStep::Fail(error) => {
                assert!(!expected.0 && !expected.1, "{text}");
                assert_eq!(error.to_string(), text);
            }
            RefusedStep::Refuse(error) => panic!("{error:?}"),
        }
    }
    for (transient, taken) in [(false, false), (false, true), (true, false), (true, true)] {
        let step = refused_step::<(), _>(Refused::Driver {
            error: 7,
            transient,
            taken,
        });
        let expected = match transient || taken {
            true => RefusedStep::Again,
            false => RefusedStep::Fail(7),
        };
        assert_eq!(step, expected);
    }
}

#[tokio::test]
async fn the_order_of_the_commands_is_kept() {
    let case = owner_stop();
    let run = |lane: Document| {
        let server = Server {
            lane: Some(lane),
            ..Server::new(&case.current)
        };
        server.run(&STEPS, &case.request)
    };
    let lane = doc! {"_id": "agt_fixture", "document_schema_version": 1_i32, "last_order": 4_i64};
    let (ended, sent) = run(lane.clone()).await;
    accepted(ended);
    let read = sent.iter().find(|command| step(command) == LANES).unwrap();
    assert_eq!(
        read.get_document("filter").unwrap()["_id"],
        "agt_fixture".into()
    );
    let written = sent.iter().find(|command| step(command) == "update agents");
    let fields = update(written.unwrap()).1.get_document("$set").unwrap();
    let work = fields
        .get_document("record")
        .unwrap()
        .get_document("work")
        .unwrap();
    assert_eq!(work["pre_restart_command_order"].to_string(), "4");
    let mut foreign = lane;
    foreign.insert("_id", "agt_other");
    let (ended, sent) = run(foreign).await;
    assert!(matches!(error(ended), AgentControlStoreError::Corrupt(_)));
    assert_eq!(writes(&sent), stopped(0));
}

#[tokio::test]
async fn only_a_new_restart_is_judged_by_the_standing_of_its_owner() {
    let judging = |stored: &ControlSnapshot, answer| Server {
        own: Some((CHECKED, 0, answer)),
        check_credit: judged,
        ..Server::new(stored)
    };
    for case in [owner_stop(), later_runtime()] {
        let server = judging(&case.current, standing(CHECKED, false));
        let (ended, sent) = server.run(&STEPS, &case.request).await;
        accepted(ended);
        let names: Vec<_> = sent.iter().map(step).collect();
        assert_eq!(names[5], CHECKED);
        let owner = case.current.sandbox.owner.as_str();
        assert_eq!(sent[5].get_document("filter").unwrap()["_id"], owner.into());
        // A refused owner changes nothing, and the rollback of the runtime stays as it is.
        let server = judging(&case.current, standing(CHECKED, true));
        let (ended, sent) = server.run(&STEPS, &case.request).await;
        assert_eq!(error(ended), AgentControlStoreError::CreditRestricted);
        assert_eq!(writes(&sent), stopped(0));
        assert_eq!(step(&sent[5]), CHECKED);
        assert_eq!(sent.len(), 7);

        let server = judging(&case.current, refused("no standing"));
        let (ended, sent) = server.run(&STEPS, &case.request).await;
        assert!(unavailable(ended).contains("no standing"));
        assert_eq!(writes(&sent), stopped(0));
        let server = judging(&case.current, transient());
        let (ended, _) = server.run(&STEPS, &case.request).await;
        assert!(matches!(ended, Ok(AdmissionAttempt::Again)));
    }
    // A repeated request gets its stored acceptance, also for an owner that is restricted now.
    let (_, receipt, stored, acceptance) = repeated();
    let server = Server {
        acceptance: Some(receipt),
        ..judging(&stored, standing(CHECKED, true))
    };
    let (ended, sent) = server.run(&STEPS, &owner_stop().request).await;
    assert!(accepted(ended).0 == acceptance);
    assert!(sent.iter().all(|command| step(command) != CHECKED));
}

#[test]
fn a_restricted_owner_is_told_so() {
    for (name, refused) in every_store_error() {
        let expected = match &refused {
            SandboxStoreError::CreditRestricted => AgentControlStoreError::CreditRestricted,
            other => AgentControlStoreError::Unavailable(other.to_string()),
        };
        match credit_error(refused) {
            ApplyError::Domain(error) => assert_eq!(error, expected, "{name}"),
            ApplyError::Driver(error) => panic!("{name}: {error}"),
        }
    }
}

#[tokio::test]
async fn a_full_workspace_is_refused_before_the_agent_is_written() {
    let case = owner_stop();
    let steps = AdmissionSteps {
        live_agents: live::<255>,
        ..STEPS
    };
    let (ended, sent) = Server::new(&case.current).run(&steps, &case.request).await;
    let expected = case.current.sandbox.limits.max_agents_per_workspace;
    let AgentControlStoreError::LimitReached { limit, live } = error(ended) else {
        panic!("another refusal");
    };
    assert_eq!((limit, live), (expected, 255));
    assert_eq!(writes(&sent), stopped(2));
}

#[tokio::test]
async fn only_an_open_first_message_reads_the_log() {
    let reads = |sent: &[Document]| {
        let names = sent.iter().map(step);
        names.filter(|name| name == READS[0]).count()
    };
    let (ended, sent) = run(&owner_stop(), None, done()).await;
    accepted(ended);
    assert_eq!(reads(&sent), 1);
    // The peer has no entry of this log, so the message cannot be proved.
    let (ended, sent) = run(&messaged(5), None, done()).await;
    error(ended);
    assert_eq!(reads(&sent), 2);
    assert_eq!(writes(&sent), stopped(0));
}

#[test]
fn every_step_keeps_the_category_of_its_error() {
    let driver = || Error::custom("no step");
    let kept = |error: ApplyError| match error {
        ApplyError::Driver(error) => error.get_custom::<&str>() == Some(&"no step"),
        ApplyError::Domain(_) => false,
    };
    assert!(kept(fence_error(FenceError::Driver(driver()))));
    assert!(kept(log_error(TransactionLogError::Driver(driver()))));
    let message = agent_commands::ApplyError::Driver(driver());
    assert!(kept(message_error(message)));
    let errors = || every_store_error().into_iter();
    for ((name, fenced), (_, logged)) in errors().zip(errors()) {
        let text = |error| match error {
            ApplyError::Domain(error) => format!("{error:?}"),
            ApplyError::Driver(error) => panic!("{name}: {error}"),
        };
        let expected = match &fenced {
            SandboxStoreError::NotFound => "NotFound".to_owned(),
            SandboxStoreError::Corrupt(detail) => {
                format!("Corrupt({detail:?})")
            }
            other => format!("Unavailable({:?})", other.to_string()),
        };
        assert_eq!(text(fence_error(FenceError::Domain(fenced))), expected);
        assert_eq!(
            text(log_error(TransactionLogError::Domain(logged))),
            expected
        );
    }
    for refused in [CommandLedgerError::Conflict, CommandLedgerError::Corrupt] {
        let refused = message_error(agent_commands::ApplyError::Domain(refused));
        assert!(matches!(
            refused,
            ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled)
        ));
    }
}
