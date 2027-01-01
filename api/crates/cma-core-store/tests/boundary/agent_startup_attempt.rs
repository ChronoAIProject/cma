use super::{
    agent_startup_application::{
        claimed_rows, failure_steps, hold_steps, read_sessions, write_sessions,
    },
    agent_startup_projection::{stored_end, Rows, StartedStore, SETTLED},
    agent_startup_refusal::{failed, purged},
    agent_startup_reservation::{custody, reserving, Looks, Reserving, PURGE},
    scripted_server::{
        accepted, failure, found, listening, matched, names, server, Commands, UNANSWERED,
    },
};
use cma_core_store::{
    agent_log_segments::startup_failure::{
        attempt::rules::*,
        claim::StartupCustody,
        reservation::{ReservedPurge, STARTUP_HOLD},
        settlement::reconcile_hold,
    },
    transaction_terminal::{join_cleanup, QuarantineCapacity},
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use layer2_core::sandbox::{lifecycle::OpExecPhase, store::SandboxStoreError};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client,
};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::time::Instant;

/// How the server answers. Everything that is not named here is accepted.
#[derive(Clone)]
struct Server {
    row: Option<Document>,
    /// The row that a read-back finds, or whatever it asked for.
    stored: Stored,
    update: Document,
    /// The commit of a transaction that wrote, and of one that only read.
    commits: (Document, Document),
    abort: Document,
}

#[derive(Clone)]
enum Stored {
    Nothing,
    Asked,
    /// The whole failure of this startup.
    Ended(Rows),
}

impl Server {
    fn holds(row: &Document) -> Self {
        Self {
            row: Some(row.clone()),
            stored: Stored::Nothing,
            update: matched(1),
            commits: (accepted(), accepted()),
            abort: accepted(),
        }
    }

    async fn start(self) -> (StartedStore, Commands) {
        let writes = Mutex::new(HashSet::new());
        let ended = AtomicBool::new(false);
        let (client, commands) = server(move |name, command| {
            let transaction = format!("{:?}{:?}", command.get("lsid"), command.get("txnNumber"));
            match name {
                "find" => self.find(command, &ended),
                "update" => {
                    writes.lock().unwrap().insert(transaction);
                    self.update.clone()
                }
                "insert" => doc! {"ok": 1, "n": 1},
                "commitTransaction" if writes.lock().unwrap().contains(&transaction) => {
                    self.commits.0.clone()
                }
                "commitTransaction" => self.commits.1.clone(),
                "abortTransaction" => self.abort.clone(),
                _ => accepted(),
            }
        })
        .await;
        (StartedStore::on(client), commands)
    }

    /// A read-back asks for the write itself. Every other read asks for the claimed row, until a
    /// read-back has found the failed Agent.
    fn find(&self, command: &Document, ended: &AtomicBool) -> Document {
        let filter = command.get_document("filter").unwrap();
        let on_agents = command.get_str("find").ok() == Some("agents");
        let asked = [PURGE, STARTUP_HOLD]
            .iter()
            .find_map(|field| Some((*field, filter.get(*field)?)));
        let failed = filter
            .get_str("status")
            .is_ok_and(|status| status == "failed");
        let after = ended.fetch_or(failed, Ordering::SeqCst);
        if let (Stored::Ended(rows), true) = (&self.stored, failed || after || !on_agents) {
            return found(match command.get_str("find").unwrap() {
                "agents" => rows.agent.clone(),
                "sandbox_events" => rows.event.clone(),
                "worktrees" => rows.tree.clone(),
                // The write first asks for rows after its own, and finds none.
                "agent_log" if filter.get_document("seq").is_ok() => None,
                "agent_log" => rows.log.clone(),
                other => panic!("{other} is not read back"),
            });
        }
        match (&self.stored, asked) {
            (Stored::Nothing, Some(_)) => found([]),
            (Stored::Nothing, None) if failed => found([]),
            (Stored::Asked, Some((field, sent))) => {
                let mut row = self.row.clone().unwrap();
                row.insert(field, sent.clone());
                found([row])
            }
            _ => found(self.row.clone()),
        }
    }
}

/// MongoDB does not know what became of a commit.
fn unknown() -> Document {
    let mut reply = failure(50, false);
    reply.insert("errorLabels", ["UnknownTransactionCommitResult"]);
    reply
}

fn silence() -> Document {
    doc! {UNANSWERED: true}
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(20)
}

/// The application runs every entry on another task.
fn sendable<T: Send>(value: T) -> T {
    value
}

/// Give the store the parents and the log of this startup.
fn prepare(store: &mut StartedStore, start: &Reserving, reads: usize) {
    store.entries = vec![start.created.clone()];
    let parents = (0..reads).map(|_| start.parents());
    store.parents.lock().unwrap().extend(parents);
}

type Reserve = Result<Option<ReservedPurge>, SandboxStoreError>;

/// Reserve the Purge of this startup while its operation answers as current this often.
async fn reserve(answers: Server, current: usize) -> (Reserve, Vec<String>, Vec<&'static str>) {
    reserve_under(&Looks::current(current), answers).await
}

async fn reserve_under(
    looks: &Looks,
    answers: Server,
) -> (Reserve, Vec<String>, Vec<&'static str>) {
    let start = reserving();
    let (mut store, commands) = answers.start().await;
    prepare(&mut store, &start, 8);
    let scope_is_current = || looks.look();
    let custody = StartupCustody {
        scope_is_current: &scope_is_current,
        ..custody(&start.claim, &start.context)
    };
    let reserved =
        sendable(custody.reserve_purge(&store, &write_sessions(), &claimed_rows(), soon())).await;
    (reserved, names(&commands), store.base.effects())
}

type Held = Result<Confirmed<()>, SandboxStoreError>;

/// Hold this startup until its next attempt.
async fn hold(answers: Server, deadline: Instant) -> (Held, Vec<String>, StartedStore) {
    hold_under(&Looks::current(usize::MAX), answers, deadline).await
}

async fn hold_under(
    looks: &Looks,
    answers: Server,
    deadline: Instant,
) -> (Held, Vec<String>, StartedStore) {
    let mut start = reserving();
    start.context.lease.phase = OpExecPhase::Executing;
    start.claim.lease = start.context.lease.clone();
    let (mut store, commands) = answers.start().await;
    prepare(&mut store, &start, 8);
    let until = start.context.lease.lease_until_ms;
    let scope_is_current = || looks.look();
    let custody = StartupCustody {
        scope_is_current: &scope_is_current,
        ..custody(&start.claim, &start.context)
    };
    let held =
        sendable(custody.schedule_hold(&store, &write_sessions(), &hold_steps(), until, deadline))
            .await;
    (held, names(&commands), store)
}

fn digest(reserved: Reserve) -> Option<Option<String>> {
    reserved.unwrap().map(|plan| {
        assert_eq!(plan.authority_fence, 2);
        plan.open_payload_sha256
    })
}

fn unavailable<T>(result: Result<T, SandboxStoreError>) -> String {
    match result {
        Err(SandboxStoreError::Unavailable(text)) => text,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("answered"),
    }
}

const READ: [&str; 2] = ["find", "find"];
const WRITE: [&str; 4] = ["find", "find", "update", "commitTransaction"];

#[test]
fn a_confirmation_carries_what_was_written() {
    assert_eq!(with_value(Confirmed::Applied(()), 7), Confirmed::Applied(7));
    assert_eq!(
        with_value(Confirmed::Replayed(()), 7),
        Confirmed::Replayed(7)
    );
    assert_eq!(with_value(Confirmed::StaleFence, 7), Confirmed::StaleFence);
    assert_eq!(with_value(Confirmed::Superseded, 7), Confirmed::Superseded);
}

#[tokio::test]
async fn only_a_current_write_is_committed() {
    type End = WriteEnd<u8, u8, u8>;
    let end =
        |written, live: bool| -> End { write_end(written, |error| *error == 3).settle(|| live) };
    let known = |confirmed| End::Abort(Ok(Some(Settled::Known(confirmed))));
    assert_eq!(end(Ok(Confirmed::Applied(7)), true), End::Commit(7));
    let lapsed = End::Abort(Ok(Some(Settled::Lapsed)));
    assert_eq!(end(Ok(Confirmed::Applied(7)), false), lapsed);
    for (refused, seen) in [
        (Confirmed::Replayed(7), Confirmed::Replayed(())),
        (Confirmed::StaleFence, Confirmed::StaleFence),
        (Confirmed::Superseded, Confirmed::Superseded),
    ] {
        assert_eq!(end(Ok(refused), true), known(seen));
    }
    assert_eq!(end(Err(3), true), End::Abort(Ok(None)));
    assert_eq!(end(Err(4), true), End::Abort(Err(4)));

    // The scope is asked before the write, with the parents, before the commit and after it.
    // The server hears nothing of a transaction without a command.
    let row = reserving().row;
    let aborted = [&WRITE[..3], &["abortTransaction"]].concat();
    for (current, sent) in [
        (0, vec![]),
        (1, vec!["find", "find", "abortTransaction"]),
        (2, aborted),
        (3, WRITE.to_vec()),
    ] {
        let (reserved, commands, _) = reserve(Server::holds(&row), current).await;
        assert_eq!(
            (digest(reserved), commands),
            (None, sent.into_iter().map(str::to_owned).collect()),
            "{current}"
        );
    }
    let (reserved, commands, effects) = reserve(Server::holds(&row), 4).await;
    assert!(digest(reserved).unwrap().is_some());
    assert_eq!(commands, WRITE);
    let effects_of_one = [
        "startup_purge_reserve",
        "publication",
        "binding",
        "parents",
        "fence",
        "pin",
    ];
    assert_eq!(effects, effects_of_one);
}

#[tokio::test]
async fn a_commit_without_an_answer_stays_unknown() {
    type End = Result<Option<Settled<u8, u8>>, u8>;
    let end = |commit| -> End { commit_end(7, commit) };
    assert_eq!(
        end(Some(CommitResolution::Committed)),
        Ok(Some(Settled::Committed(7)))
    );
    assert_eq!(end(Some(CommitResolution::Retry(3))), Ok(None));
    assert_eq!(
        end(Some(CommitResolution::Unknown(3))),
        Ok(Some(Settled::Unknown(7, Some(3))))
    );
    assert_eq!(end(Some(CommitResolution::Failed(3))), Err(3));
    assert_eq!(end(None), Ok(Some(Settled::Unknown(7, None))));

    let row = reserving().row;
    let answers = |commit| Server {
        commits: (commit, accepted()),
        ..Server::holds(&row)
    };
    // A failed commit is reported and an aborted one starts again. Neither is read back.
    let (held, commands, _) = hold(answers(failure(8000, false)), soon()).await;
    assert!(!unavailable(held).is_empty());
    assert!(commands.iter().filter(|name| *name == "find").count() == 2);
    let (held, commands, _) = hold(answers(failure(251, true)), soon()).await;
    assert!(matches!(held, Err(SandboxStoreError::Conflict)));
    assert!(commands.iter().filter(|name| *name == "update").count() == 5);
}

#[test]
fn a_commit_without_a_read_back_needs_an_answer() {
    let end = |commit| -> Result<bool, u8> { final_commit(commit) };
    assert_eq!(end(CommitResolution::Committed), Ok(true));
    assert_eq!(end(CommitResolution::Retry(3)), Ok(false));
    assert_eq!(end(CommitResolution::Unknown(4)), Err(4));
    assert_eq!(end(CommitResolution::Failed(5)), Err(5));
}

#[tokio::test]
async fn only_a_stored_write_ends_a_read_with_a_commit() {
    type End = ReadEnd<u8, u8, u8>;
    let end = |read| -> End { read_end(read) };
    let known = |confirmed| End::Abort(Ok(Seen::Known(confirmed)));
    assert_eq!(end(Ok(Some(Confirmed::Replayed(7)))), End::Commit(7));
    assert_eq!(
        end(Ok(Some(Confirmed::Applied(7)))),
        known(Confirmed::Applied(()))
    );
    assert_eq!(
        end(Ok(Some(Confirmed::StaleFence))),
        known(Confirmed::StaleFence)
    );
    assert_eq!(
        end(Ok(Some(Confirmed::Superseded))),
        known(Confirmed::Superseded)
    );
    assert_eq!(end(Ok(None)), End::Abort(Ok(Seen::Absent)));
    assert_eq!(end(Err(3)), End::Abort(Err(3)));

    let row = reserving().row;
    for (stored, answer, last) in [
        (
            Stored::Asked,
            Some(Confirmed::Replayed(())),
            "commitTransaction",
        ),
        (Stored::Nothing, None, "abortTransaction"),
    ] {
        let answers = Server {
            stored,
            ..Server::holds(&row)
        };
        let (seen, commands) = read_hold(answers, true).await;
        assert_eq!(seen.unwrap(), answer);
        assert_eq!(commands, [&READ[..], &[last]].concat());
    }
}

type SeenHold = Result<Option<Confirmed<()>>, SandboxStoreError>;

/// Read a hold back that asks only for its marker.
async fn read_hold(answers: Server, current: bool) -> (SeenHold, Vec<String>) {
    let start = reserving();
    let (store, commands) = answers.start().await;
    let expected = doc! {"_id": "agt_fixture", STARTUP_HOLD: {"operation_id": "start-test"}};
    let scope = || current;
    let seen = sendable(reconcile_hold(
        &store,
        &read_sessions(),
        &start.claim,
        &expected,
        &scope,
        soon(),
    ))
    .await;
    (seen, names(&commands))
}

#[tokio::test]
async fn a_read_counts_only_after_its_own_commit() {
    let seen = |commit| -> Seen<u8, u8> { read_commit(7, commit) };
    assert_eq!(seen(Some(CommitResolution::Committed)), Seen::Stored(7));
    assert_eq!(
        seen(Some(CommitResolution::Retry(3))),
        Seen::Unconfirmed(Some(3))
    );
    assert_eq!(
        seen(Some(CommitResolution::Unknown(4))),
        Seen::Unconfirmed(Some(4))
    );
    assert_eq!(
        seen(Some(CommitResolution::Failed(5))),
        Seen::Unconfirmed(Some(5))
    );
    assert_eq!(seen(None), Seen::Unconfirmed(None));

    let row = reserving().row;
    for commit in [failure(8000, false), failure(251, true), unknown()] {
        let answers = Server {
            stored: Stored::Asked,
            commits: (unknown(), commit),
            ..Server::holds(&row)
        };
        let (seen, _) = read_hold(answers.clone(), true).await;
        assert!(!unavailable(seen).is_empty());
        let (reserved, _, _) = reserve(answers, usize::MAX).await;
        let text = "Agent Purge reservation outcome is unconfirmed";
        assert_eq!(unavailable(reserved), text);
    }
}

/// End this startup as failed.
async fn publish(answers: Server, start: &Reserving) -> (Held, Vec<String>, Commands) {
    publish_under(&Looks::current(usize::MAX), answers, start).await
}

async fn publish_under(
    looks: &Looks,
    answers: Server,
    start: &Reserving,
) -> (Held, Vec<String>, Commands) {
    let (mut store, commands) = answers.start().await;
    prepare(&mut store, start, 8);
    let proof = purged(&start.context);
    let mut failure = failed(
        &start.claim,
        &start.context,
        &proof,
        RollbackCause::Deadline,
    );
    let scope_is_current = || looks.look();
    failure.rollback.scope_is_current = &scope_is_current;
    let published =
        sendable(failure.publish(&store, &write_sessions(), &failure_steps(), soon())).await;
    (published, names(&commands), commands)
}

/// A startup whose Purge is reserved.
fn reserved() -> Reserving {
    let mut start = reserving();
    let custody = custody(&start.claim, &start.context);
    let reservation = custody.reservation().unwrap();
    let bound = custody.bind_open_pin(&start.row, &reservation).unwrap();
    start.row.insert(PURGE, bound);
    start
}

#[tokio::test]
async fn an_overtaken_failure_is_read_back() {
    let answer = |settled: Settled<(), u8>| failed_answer(settled);
    let known = FailedAnswer::Known;
    let read_back = |commit_unknown| FailedAnswer::ReadBack { commit_unknown };
    assert_eq!(
        answer(Settled::Committed(())),
        known(Confirmed::Applied(()))
    );
    assert_eq!(answer(Settled::Lapsed), known(Confirmed::Superseded));
    assert_eq!(
        answer(Settled::Known(Confirmed::Superseded)),
        read_back(false)
    );
    assert_eq!(
        answer(Settled::Known(Confirmed::StaleFence)),
        known(Confirmed::StaleFence)
    );
    assert_eq!(
        answer(Settled::Known(Confirmed::Replayed(()))),
        known(Confirmed::Replayed(()))
    );
    assert_eq!(answer(Settled::Unknown((), None)), read_back(true));

    let start = reserved();
    let (published, commands, sent) = publish(Server::holds(&start.row), &start).await;
    assert_eq!(published.unwrap(), Confirmed::Applied(()));
    // The guard, the Agent, its Worktree and the end of the lease.
    let writes = ["update"; 4];
    assert_eq!(
        commands,
        [&READ[..], &writes, &["commitTransaction"]].concat()
    );
    let last = last_update(&sent);
    let set = last.get_document("$set").unwrap();
    let mut fields: Vec<_> = set.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(fields, [SETTLED, "startup_failure_receipt.sandbox_event"]);
    let unset = last.get_document("$unset").unwrap();
    assert_eq!(unset.len(), 15);
    assert!(!unset.contains_key("op_lease.op_fence"));

    // Another writer changed the Agent. Its failure is searched once.
    let overtaken = |stored| Server {
        update: matched(0),
        stored,
        ..Server::holds(&start.row)
    };
    let (published, commands, _) = publish(overtaken(Stored::Nothing), &start).await;
    assert_eq!(published.unwrap(), Confirmed::Superseded);
    let aborts = commands.iter().filter(|name| *name == "abortTransaction");
    assert_eq!(aborts.count(), 2);

    // The writer was this startup itself, and its first answer was lost.
    let bound = start.row.get_document(PURGE).unwrap();
    let own = stored_end(&start.claim, &start.context, bound);
    let (published, _, sent) = publish(overtaken(Stored::Ended(own)), &start).await;
    assert_eq!(published, Ok(Confirmed::Replayed(())), "{sent:?}");
}

fn last_update(commands: &Commands) -> Document {
    let commands = commands.lock().unwrap();
    let last = commands
        .iter()
        .rev()
        .find_map(|sent| sent.get_array("updates").ok());
    let update = last.unwrap().last().unwrap().as_document().unwrap();
    update.get_document("u").unwrap().clone()
}

#[tokio::test]
async fn an_unknown_failure_is_never_a_refusal() {
    let unanswered = Unanswered {
        conflict: 4,
        unconfirmed: 5,
    };
    let answer = |seen: Seen<(), u8>, commit_unknown, live: bool| {
        failed_read(seen, commit_unknown, unanswered).settle(|| live)
    };
    for commit_unknown in [true, false] {
        let read = |seen| answer(seen, commit_unknown, true);
        assert_eq!(read(Seen::Stored(())), Ok(Confirmed::Replayed(())));
        assert_eq!(
            answer(Seen::Stored(()), commit_unknown, false),
            Ok(Confirmed::Superseded)
        );
        assert_eq!(
            read(Seen::Known(Confirmed::StaleFence)),
            Ok(Confirmed::StaleFence)
        );
        assert_eq!(read(Seen::Unconfirmed(None)), Err(5));
        assert_eq!(read(Seen::Unconfirmed(Some(1))), Err(5));
    }
    assert_eq!(answer(Seen::Absent, true, true), Err(5));
    assert_eq!(answer(Seen::Absent, false, true), Ok(Confirmed::Superseded));
    assert_eq!(answer(Seen::Expired, true, true), Err(5));
    assert_eq!(answer(Seen::Expired, false, true), Err(4));

    let start = reserved();
    let answers = Server {
        commits: (unknown(), accepted()),
        ..Server::holds(&start.row)
    };
    let (published, commands, _) = publish(answers.clone(), &start).await;
    let text = "Agent startup failure commit remains unconfirmed";
    assert_eq!(unavailable(published), text);
    assert_eq!(commands.last().unwrap(), "abortTransaction");
}

#[tokio::test]
async fn a_purge_needs_its_stored_reservation() {
    let answer = |settled: Settled<u8, u8>, live: bool| reserved_answer(settled).settle(|| live);
    assert_eq!(answer(Settled::Committed(7), true), Reserved::Send(7));
    assert_eq!(answer(Settled::Committed(7), false), Reserved::Nothing);
    assert_eq!(answer(Settled::Lapsed, true), Reserved::Nothing);
    assert_eq!(
        answer(Settled::Known(Confirmed::StaleFence), true),
        Reserved::Nothing
    );
    assert_eq!(
        answer(Settled::Unknown(7, Some(3)), true),
        Reserved::ReadBack(7)
    );

    // A claim of another operation opens no session.
    let mut start = reserving();
    start.context.lease.op_id = "other".into();
    let (store, commands) = Server::holds(&start.row).start().await;
    let custody = custody(&start.claim, &start.context);
    let (sessions, claimed) = (write_sessions(), claimed_rows());
    let refused = custody
        .reserve_purge(&store, &sessions, &claimed, soon())
        .await;
    assert!(matches!(
        refused,
        Err(SandboxStoreError::InvalidTransaction(_))
    ));
    assert!(commands.lock().unwrap().is_empty() && store.base.effects().is_empty());

    // A write that matches no row keeps nothing.
    let answers = Server {
        update: matched(0),
        ..Server::holds(&start.row)
    };
    let (reserved, commands, _) = reserve(answers, usize::MAX).await;
    assert_eq!(digest(reserved), None);
    assert_eq!(
        commands,
        ["find", "find", "update", "find", "abortTransaction"]
    );
}

#[tokio::test]
async fn an_unknown_reservation_permits_no_purge() {
    let answer = |seen: Seen<u8, u8>, live: bool| reserved_read(seen).settle(|| live);
    assert_eq!(answer(Seen::Stored(7), true), Some(Some(7)));
    assert_eq!(answer(Seen::Stored(7), false), Some(None));
    assert_eq!(answer(Seen::Known(Confirmed::Superseded), true), Some(None));
    for seen in [
        Seen::Absent,
        Seen::Expired,
        Seen::Unconfirmed(None),
        Seen::Unconfirmed(Some(3)),
    ] {
        assert_eq!(answer(seen, true), None);
    }

    let row = reserving().row;
    let answers = |stored| Server {
        commits: (unknown(), accepted()),
        stored,
        ..Server::holds(&row)
    };
    let (reserved, commands, _) = reserve(answers(Stored::Asked), usize::MAX).await;
    assert!(digest(reserved).unwrap().is_some());
    assert_eq!(commands.last().unwrap(), "commitTransaction");
    assert_eq!(commands[commands.len() - 3..commands.len() - 1], READ);
    let (reserved, _, _) = reserve(answers(Stored::Nothing), usize::MAX).await;
    let text = "Agent Purge reservation outcome is unconfirmed";
    assert_eq!(unavailable(reserved), text);
}

#[tokio::test]
async fn only_an_unknown_hold_is_read_back() {
    let answer = |settled: Settled<u8, u8>| held_answer(settled);
    assert_eq!(answer(Settled::Committed(7)), Ok(Confirmed::Applied(())));
    assert_eq!(answer(Settled::Lapsed), Ok(Confirmed::Superseded));
    assert_eq!(
        answer(Settled::Known(Confirmed::StaleFence)),
        Ok(Confirmed::StaleFence)
    );
    assert_eq!(answer(Settled::Unknown(7, Some(3))), Err((7, Some(3))));
    assert_eq!(answer(Settled::Unknown(7, None)), Err((7, None)));

    let row = reserving().row;
    let (held, commands, store) = hold(Server::holds(&row), soon()).await;
    assert_eq!(held.unwrap(), Confirmed::Applied(()));
    assert_eq!(commands, WRITE);
    let effects = [
        "startup_hold",
        "publication",
        "binding",
        "parents",
        "fence",
        "pin",
        "scan",
    ];
    assert_eq!(store.base.effects(), effects);

    // Only the running operation of the claim may hold it.
    let start = reserving();
    let (store, commands) = Server::holds(&row).start().await;
    let held = custody(&start.claim, &start.context)
        .schedule_hold(&store, &write_sessions(), &hold_steps(), 1, soon())
        .await;
    assert_eq!(held.unwrap(), Confirmed::Superseded);
    assert!(commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_hold_that_is_not_found_has_no_answer() {
    let answer = |seen: Seen<(), u8>, live: bool| held_read(seen).settle(|| live);
    assert_eq!(
        answer(Seen::Stored(()), true),
        Ok(Some(Confirmed::Replayed(())))
    );
    assert_eq!(
        answer(Seen::Stored(()), false),
        Ok(Some(Confirmed::Superseded))
    );
    let stale = Seen::Known(Confirmed::StaleFence);
    assert_eq!(answer(stale, true), Ok(Some(Confirmed::StaleFence)));
    for seen in [Seen::Absent, Seen::Expired, Seen::Unconfirmed(None)] {
        assert_eq!(answer(seen, true), Ok(None));
    }
    assert_eq!(answer(Seen::Unconfirmed(Some(3)), true), Err(3));

    let row = reserving().row;
    let answers = |stored| Server {
        commits: (unknown(), accepted()),
        stored,
        ..Server::holds(&row)
    };
    let (held, _, _) = hold(answers(Stored::Asked), soon()).await;
    assert_eq!(held.unwrap(), Confirmed::Replayed(()));
    // The caller gets the error of the unknown commit.
    let (held, _, _) = hold(answers(Stored::Nothing), soon()).await;
    assert!(unavailable(held).contains("fixture"));
    // A scope that ended is known before the row is read.
    let (seen, commands) = read_hold(answers(Stored::Asked), false).await;
    assert_eq!(seen.unwrap(), Some(Confirmed::Superseded));
    assert_eq!(commands, ["find", "abortTransaction"]);
    let mut other = row.clone();
    other
        .get_document_mut("op_lease")
        .unwrap()
        .insert("op_fence", 2_i64);
    let (seen, _) = read_hold(Server::holds(&other), true).await;
    assert_eq!(seen.unwrap(), Some(Confirmed::StaleFence));
}

/// A look may publish what it sees. An answer that does not depend on it never looks.
#[tokio::test]
async fn the_operation_is_asked_only_where_an_answer_depends_on_it() {
    let row = reserving().row;
    let server = || Server::holds(&row);
    let written = |update| Server { update, ..server() };
    let unanswered = |stored| Server {
        commits: (unknown(), accepted()),
        stored,
        ..server()
    };
    // Before the write, with the parents, before the commit and after it. A read-back asks before
    // it starts, in its transaction, with the parents and after it.
    for (answers, asked) in [
        (server(), 4),
        (written(matched(0)), 2),
        (written(failure(8000, false)), 2),
        (written(failure(112, true)), 5 * 2),
        (unanswered(Stored::Asked), 3 + 4),
        (unanswered(Stored::Nothing), 3 + 2),
    ] {
        let looks = Looks::current(usize::MAX);
        let (_, commands, _) = reserve_under(&looks, answers).await;
        assert_eq!(looks.count(), asked, "{commands:?}");
    }
    // Before the first session and with the parents of each write. A hold is committed without a
    // look.
    for (answers, asked) in [
        (server(), 2),
        (written(failure(8000, false)), 2),
        (written(failure(112, true)), 1 + 5),
        (unanswered(Stored::Asked), 2 + 2),
        (unanswered(Stored::Nothing), 2 + 1),
    ] {
        let looks = Looks::current(usize::MAX);
        let (_, commands, _) = hold_under(&looks, answers, soon()).await;
        assert_eq!(looks.count(), asked, "{commands:?}");
    }
    // A claim of another phase holds nothing and is not asked.
    let (start, looks) = (reserving(), Looks::current(usize::MAX));
    let scope_is_current = || looks.look();
    let (store, _) = server().start().await;
    let other = StartupCustody {
        scope_is_current: &scope_is_current,
        ..custody(&start.claim, &start.context)
    };
    let held = other
        .schedule_hold(&store, &write_sessions(), &hold_steps(), 1, soon())
        .await;
    assert_eq!(held.unwrap(), Confirmed::Superseded);
    assert_eq!(looks.count(), 0);

    let start = reserved();
    let bound = start.row.get_document(PURGE).unwrap();
    let own = stored_end(&start.claim, &start.context, bound);
    let answers = |update, stored| Server {
        update,
        stored,
        ..Server::holds(&start.row)
    };
    for (answers, asked) in [
        (Server::holds(&start.row), 3),
        (answers(failure(8000, false), Stored::Nothing), 2),
        (answers(matched(0), Stored::Nothing), 2 + 1),
        (answers(matched(0), Stored::Ended(own)), 2 + 2),
    ] {
        let looks = Looks::current(usize::MAX);
        let (_, commands, _) = publish_under(&looks, answers, &start).await;
        assert_eq!(looks.count(), asked, "{commands:?}");
    }
}

#[tokio::test]
async fn a_write_is_repeated_until_its_attempts_or_its_deadline_end() {
    let row = reserving().row;
    let answers = Server {
        update: failure(112, true),
        ..Server::holds(&row)
    };
    let (held, commands, store) = hold(answers, soon()).await;
    assert!(matches!(held, Err(SandboxStoreError::Conflict)));
    let count = |name| commands.iter().filter(|sent| *sent == name).count();
    assert_eq!((count("update"), count("abortTransaction")), (5, 5));
    let sessions = store.base.effects();
    let opened = sessions.iter().filter(|effect| **effect == "startup_hold");
    assert_eq!(opened.count(), 5);

    let (held, commands, store) = hold(Server::holds(&row), Instant::now()).await;
    assert!(matches!(held, Err(SandboxStoreError::Conflict)));
    assert!(commands.is_empty() && store.base.effects().is_empty());
}

#[test]
fn an_attempt_starts_only_before_its_deadline() {
    assert!(attempt_starts(Some(1)));
    // At the deadline itself, and when the deadline ended the wait.
    assert!(!attempt_starts(Some(0)));
    assert!(!attempt_starts(None));
}

#[tokio::test]
async fn only_a_transient_driver_error_starts_again() {
    let row = reserving().row;
    let answers = Server {
        update: failure(8000, false),
        ..Server::holds(&row)
    };
    let (held, commands, _) = hold(answers, soon()).await;
    assert!(unavailable(held).contains("fixture"));
    let aborted = [&WRITE[..3], &["abortTransaction"]].concat();
    assert_eq!(commands, aborted);
    // A damaged row is an error of the store.
    let mut damaged = row.clone();
    damaged.insert(STARTUP_HOLD, "damaged");
    let (held, commands, _) = hold(Server::holds(&damaged), soon()).await;
    assert!(matches!(held, Err(SandboxStoreError::Corrupt(_))));
    assert_eq!(commands, ["find", "find", "abortTransaction"]);
}

/// An address at which no server listens.
const NO_SERVER: &str = "mongodb://127.0.0.1:1";

/// Cleanup with one slot, which opens its sessions at this server.
async fn one_slot(server: &str) -> Arc<QuarantineCapacity> {
    let options = ClientOptions::parse(server).await.unwrap();
    let limit = Duration::from_secs(5);
    Arc::new(QuarantineCapacity::with_limits(1, limit, options))
}

#[tokio::test]
async fn a_busy_cleanup_or_a_late_session_ends_a_write() {
    let start = reserving();
    let (mut store, commands) = Server::holds(&start.row).start().await;
    store.admission = Duration::from_secs(60);
    let custody = custody(&start.claim, &start.context);
    let deadline = Instant::now() + Duration::from_millis(100);
    let (sessions, claimed) = (write_sessions(), claimed_rows());
    let late = custody
        .reserve_purge(&store, &sessions, &claimed, deadline)
        .await;
    assert!(matches!(late, Err(SandboxStoreError::Conflict)));
    assert!(names(&commands).is_empty());
    assert_eq!(store.base.effects(), ["startup_purge_reserve"]);

    let cleanup = one_slot(NO_SERVER).await;
    store.cleanup = Arc::clone(&cleanup);
    let slot = cleanup.try_reserve().unwrap();
    let busy = custody
        .reserve_purge(&store, &sessions, &claimed, soon())
        .await;
    let refused = SandboxStoreError::TransactionCleanupCapacityExhausted;
    assert_eq!(busy.err().unwrap().to_string(), refused.to_string());
    assert!(store.base.effects().is_empty());
    drop(slot);
}

#[tokio::test]
async fn a_busy_cleanup_ends_a_read() {
    let start = reserving();
    let (mut store, commands) = Server::holds(&start.row).start().await;
    let cleanup = one_slot(NO_SERVER).await;
    store.cleanup = Arc::clone(&cleanup);
    let slot = cleanup.try_reserve().unwrap();
    let custody = custody(&start.claim, &start.context);
    let sent = custody.reservation().unwrap();
    let (sessions, claimed) = (read_sessions(), claimed_rows());
    let busy = custody
        .reconcile_reservation(&store, &sessions, &claimed, &sent, soon())
        .await;
    let refused = SandboxStoreError::TransactionCleanupCapacityExhausted;
    assert_eq!(busy.err().unwrap().to_string(), refused.to_string());
    drop(slot);
    // Neither a late nor an ended operation opens a session.
    let late = custody
        .reconcile_reservation(&store, &sessions, &claimed, &sent, Instant::now())
        .await;
    let text = "Agent Purge reservation outcome is unconfirmed";
    assert_eq!(unavailable(late), text);
    let ended = StartupCustody {
        scope_is_current: &|| false,
        ..custody
    };
    let ended = ended
        .reconcile_reservation(&store, &sessions, &claimed, &sent, soon())
        .await;
    assert!(ended.unwrap().is_none());
    assert!(names(&commands).is_empty() && cleanup.available_slots() == 1);
}

#[tokio::test]
async fn a_deadline_hands_the_session_to_its_cleanup() {
    let row = reserving().row;
    let live = Server::holds(&row);
    let cases = [
        (
            "the write",
            Server {
                update: silence(),
                ..live.clone()
            },
            "Conflict",
        ),
        (
            "the abort",
            Server {
                update: failure(112, true),
                abort: silence(),
                ..live.clone()
            },
            "Conflict",
        ),
        (
            "the commit",
            Server {
                commits: (silence(), accepted()),
                ..live.clone()
            },
            "unconfirmed",
        ),
    ];
    let waits = cases.map(|(what, answers, expected)| async move {
        let mut start = reserving();
        start.context.lease.phase = OpExecPhase::Executing;
        start.claim.lease = start.context.lease.clone();
        let (mut store, _) = answers.start().await;
        prepare(&mut store, &start, 8);
        let custody = custody(&start.claim, &start.context);
        let deadline = Instant::now() + Duration::from_secs(1);
        let cleanup = Arc::clone(&store.cleanup);
        let (sessions, steps) = (write_sessions(), hold_steps());
        let held = custody.schedule_hold(&store, &sessions, &steps, 1, deadline);
        let held = join_cleanup(held).await;
        match held {
            Err(SandboxStoreError::Conflict) => assert_eq!(expected, "Conflict", "{what}"),
            other => {
                let text = "Agent startup hold commit remains unconfirmed";
                assert_eq!(
                    (unavailable(other).as_str(), expected),
                    (text, "unconfirmed"),
                    "{what}"
                );
            }
        }
        assert_eq!(
            (cleanup.retained_sessions(), cleanup.is_saturated()),
            (0, false),
            "{what}"
        );
    });
    futures_util::future::join_all(waits).await;

    // The server answers no command but the end of a session. The one cleanup gets the session of
    // the write and of the read.
    let (silent, commands) = listening(|name, _| match name {
        "killSessions" => accepted(),
        _ => silence(),
    })
    .await;
    let start = reserving();
    let mut store = StartedStore::on(Client::with_uri_str(&silent).await.unwrap());
    let cleanup = one_slot(&silent).await;
    store.cleanup = Arc::clone(&cleanup);
    let custody = custody(&start.claim, &start.context);
    let deadline = || Instant::now() + Duration::from_millis(100);
    let (sessions, claimed) = (write_sessions(), claimed_rows());
    let late = custody.reserve_purge(&store, &sessions, &claimed, deadline());
    let late = join_cleanup(late).await;
    assert_eq!(late.err(), Some(SandboxStoreError::Conflict));
    let sent = custody.reservation().unwrap();
    let read = &sessions.read_back;
    let late = custody.reconcile_reservation(&store, read, &claimed, &sent, deadline());
    let late = join_cleanup(late).await;
    assert!(!unavailable(late).is_empty());
    let sent = commands.lock().unwrap();
    let ended = sent
        .iter()
        .filter(|command| command.contains_key("killSessions"))
        .count();
    assert_eq!((ended, cleanup.available_slots()), (2, 1));
}
