use super::{
    agent_startup_application::lineage_steps,
    agent_startup_projection::{expected, steps, StartedStore, AT, SETTLED},
    agent_startup_reservation::{reserving, Looks, Reserving, PURGE},
    command_row_authority::command,
    scripted_server::{accepted, failure, found, matched, names, server, Commands},
};
use cma_core_store::{
    agent_log_segments::startup_failure::claim::StartupHierarchy,
    agent_log_segments::startup_failure::lineage::{
        reject_lineage, rules::*, same_startup_operation, same_startup_parent_identity,
        startup_write_filter,
    },
    sandbox_storage::agent_records::agent_document,
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    OpExecPhase,
};
use layer2_core::{
    sandbox::{
        store::{AgentStartupClaim, SandboxStoreError},
        AgentOrigin, WorktreeStatus,
    },
    SubjectId,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};
use std::time::Duration;
use tokio::time::Instant;

/// A startup that touched nothing yet, with its row and the parents that it finds.
struct Unopened {
    claim: AgentStartupClaim,
    row: Document,
    start: Reserving,
}

fn unopened() -> Unopened {
    let mut start = reserving();
    // Only an Agent of a lifecycle admission can have left nothing behind.
    start.claim.agent.origin = AgentOrigin::Lifecycle {
        operation_id: "revive".into(),
    };
    let claim = start.claim.clone();
    let mut row = start.row.clone();
    row.extend(agent_document(&claim.agent).unwrap());
    row.remove("startup_open_payload");
    row.remove("startup_open_provenance");
    row.insert("op_lease", serialize_to_bson(&claim.lease).unwrap());
    Unopened { claim, row, start }
}

/// The parents of this startup, after another owner took the Workspace.
fn foreign(start: &Unopened) -> StartupHierarchy {
    let mut parents = start.start.parents();
    parents.workspace.owner = SubjectId("other".into());
    parents
}

/// What the server holds and how it answers a write and the end of a transaction.
pub(super) struct Server {
    pub(super) row: Option<Document>,
    pub(super) log: Option<Document>,
    pub(super) update: Document,
    pub(super) commit: Document,
    pub(super) abort: Document,
}

impl Server {
    pub(super) fn holds(row: &Document) -> Self {
        Self {
            row: Some(row.clone()),
            log: None,
            update: matched(1),
            commit: accepted(),
            abort: accepted(),
        }
    }

    pub(super) async fn start(self) -> (StartedStore, Commands) {
        let (client, commands) = server(move |name, command| match name {
            "find" if command.get_str("find").is_ok_and(|on| on == "agent_log") => {
                found(self.log.clone())
            }
            "find" => found(self.row.clone()),
            "update" => self.update.clone(),
            "insert" => doc! {"ok": 1, "n": 1},
            "commitTransaction" => self.commit.clone(),
            "abortTransaction" => self.abort.clone(),
            _ => accepted(),
        })
        .await;
        (StartedStore::on(client), commands)
    }
}

type Refused = Result<bool, SandboxStoreError>;

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(20)
}

/// Refuse this startup while its operation answers as current this often.
async fn refuse(
    start: &Unopened,
    store: &mut StartedStore,
    parents: Vec<StartupHierarchy>,
    current: usize,
) -> Refused {
    refuse_under(&Looks::current(current), start, store, parents).await
}

async fn refuse_under(
    looks: &Looks,
    start: &Unopened,
    store: &mut StartedStore,
    parents: Vec<StartupHierarchy>,
) -> Refused {
    store.entries = vec![start.start.created.clone()];
    store
        .parents
        .lock()
        .unwrap()
        .extend(parents.into_iter().rev());
    let scope_is_current = || looks.look();
    let lent = lineage_steps();
    let refused = reject_lineage(
        store.logs(),
        &lent,
        &start.claim,
        &scope_is_current,
        AT,
        soon(),
    );
    // The application runs it on another task.
    fn sendable<T: Send>(value: T) -> T {
        value
    }
    sendable(refused).await
}

fn is_conflict(refused: &Refused) -> bool {
    matches!(refused, Err(SandboxStoreError::Conflict))
}

#[tokio::test]
async fn only_a_running_untouched_startup_is_refused() {
    let running = OpExecPhase::Executing;
    assert!(refusal_admitted(MajorOpKind::StartAgent, running, true));
    assert!(!refusal_admitted(MajorOpKind::StartAgent, running, false));
    assert!(!refusal_admitted(MajorOpKind::StopAgent, running, true));
    let ending = OpExecPhase::FencingRollback;
    assert!(!refusal_admitted(MajorOpKind::StartAgent, ending, true));

    let changes: [fn(&mut AgentStartupClaim); 3] = [
        |claim| claim.lease.op_kind = MajorOpKind::StopAgent,
        |claim| claim.lease.phase = OpExecPhase::FencingRollback,
        |claim| claim.agent.conversation.conversation_id = Some("conversation".into()),
    ];
    for change in changes {
        let mut start = unopened();
        change(&mut start.claim);
        let (mut store, commands) = Server::holds(&start.row).start().await;
        let parents = vec![foreign(&start)];
        assert!(!refuse(&start, &mut store, parents, usize::MAX)
            .await
            .unwrap());
        assert!(names(&commands).is_empty() && store.base.effects().is_empty());
    }
}

#[test]
fn a_renewed_lease_names_the_same_operation() {
    let claimed = || LeaseObservation {
        id: "start",
        kind: MajorOpKind::StartAgent,
        fence: 4,
        owner: "member",
        until_ms: 30,
        deadline_ms: 90,
        phase: OpExecPhase::Executing,
        origin: 2,
    };
    let same = |change: fn(&mut LeaseObservation<'static>)| {
        let mut stored = claimed();
        change(&mut stored);
        same_operation(&stored, &claimed())
    };
    assert!(same(|_| {}) && same(|lease| lease.until_ms = 60));
    let changes: [(&str, fn(&mut LeaseObservation<'static>)); 7] = [
        ("id", |lease| lease.id = "other"),
        ("kind", |lease| lease.kind = MajorOpKind::StopAgent),
        ("fence", |lease| lease.fence = 5),
        ("owner", |lease| lease.owner = "other"),
        ("deadline", |lease| lease.deadline_ms = 91),
        ("phase", |lease| lease.phase = OpExecPhase::FencingRollback),
        ("origin", |lease| lease.origin = 3),
    ];
    for (fact, change) in changes {
        assert!(!same(change), "{fact}");
    }

    let claim = unopened().claim;
    let mut stored = claim.lease.clone();
    stored.lease_until_ms += 1000;
    assert!(same_startup_operation(&stored, &claim.lease));
    stored.op_fence += 1;
    assert!(!same_startup_operation(&stored, &claim.lease));
}

#[tokio::test]
async fn only_an_unopened_startup_is_refused() {
    let claim = unopened().claim;
    let (claimed, lease) = (claim.lease.observe(), claim.lease.observe());
    let taken = LeaseObservation {
        fence: 9,
        ..claim.lease.observe()
    };
    let own = |untouched, stored: Option<&LeaseObservation<'_>>, record: Result<bool, u8>| {
        unopened_startup(untouched, stored, &claimed, || record)
    };
    assert_eq!(own(true, Some(&lease), Ok(true)), Ok(true));
    assert_eq!(own(true, Some(&lease), Ok(false)), Ok(false));
    assert_eq!(own(true, Some(&lease), Err(3)), Err(3));
    // The record of another operation is not compared.
    for (untouched, stored) in [(false, Some(&lease)), (true, Some(&taken)), (true, None)] {
        let compared = unopened_startup(untouched, stored, &claimed, || -> Result<bool, u8> {
            panic!("the record belongs to another operation")
        });
        assert_eq!(compared, Ok(false));
    }

    // A row that another writer changed keeps its startup. So does a missing one.
    let start = unopened();
    let mut later = start.row.clone();
    let lease = later.get_document_mut("op_lease").unwrap();
    lease.insert("owner_member", "other");
    let mut changed = start.claim.agent.clone();
    changed.title = Some("changed".into());
    let mut record = agent_document(&changed).unwrap();
    record.insert("op_lease", start.row.get("op_lease").unwrap().clone());
    for row in [Some(later), Some(record), None] {
        let answers = Server {
            row,
            ..Server::holds(&start.row)
        };
        let (mut store, commands) = answers.start().await;
        let parents = vec![foreign(&start)];
        assert!(!refuse(&start, &mut store, parents, usize::MAX)
            .await
            .unwrap());
        assert_eq!(names(&commands).last().unwrap(), "abortTransaction");
        assert_eq!(store.base.effects(), ["startup_reject_lineage"]);
    }
}

#[test]
fn a_startup_knows_its_parents_by_what_never_changes() {
    let start = unopened();
    let same = |change: fn(&mut StartupHierarchy)| {
        let mut held = start.start.parents();
        change(&mut held);
        same_startup_parent_identity(&held, &start.claim)
    };
    assert!(same(|_| {}));
    // An ordinary change of a parent leaves its identity.
    assert!(same(|held| held.sandbox.revision += 1));
    assert!(same(|held| held.workspace.owner = SubjectId("other".into())));
    assert!(same(|held| held.workspace.resolved_commit = None));
    let changes: [(&str, fn(&mut StartupHierarchy)); 13] = [
        ("Sandbox", |held| held.sandbox.id.0 = "other".into()),
        ("Sandbox time", |held| {
            held.sandbox.created_at = "other".into()
        }),
        ("Sandbox fence", |held| held.sandbox_fence = None),
        ("runtime", |held| held.sandbox.runtime = None),
        ("boot", |held| {
            held.sandbox.runtime.as_mut().unwrap().boot_id = None
        }),
        ("generation", |held| {
            held.sandbox.lifecycle.runtime_generation_high_water += 1
        }),
        ("home", |held| held.sandbox.lifecycle.home = None),
        ("home volume", |held| {
            held.sandbox.lifecycle.home.as_mut().unwrap().receipt = None
        }),
        ("Workspace", |held| held.workspace.id.0 = "other".into()),
        ("name", |held| held.workspace.name = "other".into()),
        ("Workspace time", |held| {
            held.workspace.created_at = "other".into()
        }),
        ("Workspace fence", |held| held.workspace_fence = Some(8)),
        ("both runtimes", |held| held.sandbox.runtime = None),
    ];
    for (fact, change) in changes {
        assert!(!same(change), "{fact}");
    }
    // Two missing runtimes are not the same runtime.
    let mut claim = start.claim.clone();
    claim.sandbox.runtime = None;
    let mut held = start.start.parents();
    held.sandbox.runtime = None;
    assert!(!same_startup_parent_identity(&held, &claim));
}

#[tokio::test]
async fn a_startup_is_refused_below_a_foreign_or_changed_workspace() {
    fn lineage<'a>(owner: &'a str, commit: Option<&'a str>, base: &'a str) -> Lineage<'a> {
        Lineage {
            claimed_parents: true,
            owner,
            agent_owner: "owner",
            commit,
            base,
        }
    }
    let step = |found: Option<&Lineage<'_>>, refused: Option<&u8>| {
        lineage_step(found.map(|lineage| (lineage, &1)), refused, |a, b| a == b)
    };
    let own = lineage("owner", Some("base"), "base");
    let unmade = lineage("owner", None, "");
    let unknown = Lineage {
        claimed_parents: false,
        ..lineage("other", None, "base")
    };
    for keeps in [Some(&own), Some(&unmade), None] {
        assert_eq!(step(keeps, None), LineageStep::Keep);
        assert_eq!(step(keeps, Some(&1)), LineageStep::Conflict);
    }
    for refuses in [
        lineage("other", Some("base"), "base"),
        lineage("other", None, ""),
        lineage("owner", Some("next"), "base"),
        lineage("owner", None, "base"),
    ] {
        assert_eq!(step(Some(&refuses), None), LineageStep::Reject);
        assert_eq!(step(Some(&refuses), Some(&1)), LineageStep::Reject);
        assert_eq!(step(Some(&refuses), Some(&2)), LineageStep::Conflict);
    }
    assert_eq!(step(Some(&unknown), None), LineageStep::Keep);
    assert_eq!(step(Some(&unknown), Some(&2)), LineageStep::Keep);

    let start = unopened();
    let changed = |change: fn(&mut StartupHierarchy)| {
        let mut parents = start.start.parents();
        change(&mut parents);
        parents
    };
    let refused = [
        foreign(&start),
        changed(|held| held.workspace.resolved_commit = Some("base-15".into())),
        changed(|held| held.workspace.resolved_commit = None),
    ];
    for parents in refused {
        let (mut store, commands) = Server::holds(&start.row).start().await;
        assert!(refuse(&start, &mut store, vec![parents], 2).await.unwrap());
        assert_eq!(names(&commands).last().unwrap(), "commitTransaction");
    }
    let kept = [
        Some(start.start.parents()),
        Some(changed(|held| {
            held.workspace.owner = SubjectId("other".into());
            held.worktree.revision += 1;
        })),
        Some(changed(|held| {
            held.workspace.owner = SubjectId("other".into());
            held.sandbox_fence = None;
        })),
        None,
    ];
    for parents in kept {
        let (mut store, commands) = Server::holds(&start.row).start().await;
        let parents = parents.into_iter().collect();
        assert!(!refuse(&start, &mut store, parents, 2).await.unwrap());
        assert_eq!(names(&commands), ["find", "find", "abortTransaction"]);
        let read = ["startup_reject_lineage", "found parents"];
        assert_eq!(store.base.effects(), read);
    }
}

#[tokio::test]
async fn a_refused_startup_fails_only_its_waiting_command() {
    let equal = |a: &u8, b: &u8| a == b;
    let started = |receipt, hold| StartedCommand { receipt, hold };
    let own = started(Some(&1), Some("hold"));
    assert!(command_waits(&own, &own, true, equal));
    assert!(!command_waits(&own, &own, false, equal));
    for pending in [true, false] {
        let none = started(None, None);
        assert!(command_waits(&none, &none, pending, equal));
        for other in [
            started(Some(&2), Some("hold")),
            started(Some(&1), Some("other")),
            started(Some(&1), None),
            started(None, Some("hold")),
            none,
        ] {
            assert!(!command_waits(&other, &own, pending, equal));
            assert!(!command_waits(&own, &other, pending, equal));
        }
    }

    // The command is read before the receiver is fenced and is failed after every other write.
    let receipt = command().receipt;
    let mut start = unopened();
    start.claim.first_command = Some(receipt.clone());
    let read = ["startup_reject_lineage", "found parents"];
    let all = [&read[..], &["fence", "pin", "scan", "event", "settle"]].concat();
    let other = (command_named("command-2"), true);
    for (stored, held, refused, effects) in [
        ((receipt.clone(), true), (true, true), true, all.clone()),
        ((receipt.clone(), false), (true, true), false, read.to_vec()),
        (other, (true, true), false, read.to_vec()),
        (
            (receipt.clone(), true),
            (false, true),
            false,
            [&read[..], &["fence"]].concat(),
        ),
        (
            (receipt.clone(), true),
            (true, false),
            false,
            [&read[..], &["fence", "pin"]].concat(),
        ),
    ] {
        let (mut store, commands) = Server::holds(&start.row).start().await;
        store.command = Some((stored.0, false));
        store.pending = stored.1;
        store.held = held;
        let parents = vec![foreign(&start)];
        assert_eq!(
            refuse(&start, &mut store, parents, 2).await.unwrap(),
            refused
        );
        assert_eq!(store.base.effects(), effects);
        let last = if refused {
            "commitTransaction"
        } else {
            "abortTransaction"
        };
        assert_eq!(names(&commands).last().unwrap(), last);
    }
}

pub(super) fn command_named(id: &str) -> layer2_core::sandbox::agent_io::AdmissionReceipt {
    let mut receipt = command().receipt;
    receipt.envelope.command_id.0 = id.into();
    receipt
}

#[tokio::test]
async fn a_refusal_is_committed_only_while_it_is_current() {
    let conflicts = |error: &u8| *error == 3;
    let end =
        |written, live: bool, attempt| refusal_end(written, conflicts, attempt, 5).settle(|| live);
    assert_eq!(end(Ok(true), true, 0), RefusalEnd::Commit);
    assert_eq!(end(Ok(true), false, 0), RefusalEnd::Keep);
    assert_eq!(end(Ok(false), true, 0), RefusalEnd::Keep);
    assert_eq!(end(Err(3), true, 3), RefusalEnd::Repeat(3));
    assert_eq!(end(Err(3), true, 4), RefusalEnd::Fail(3));
    assert_eq!(end(Err(4), true, 0), RefusalEnd::Fail(4));

    // The operation is asked before the session and before the commit.
    let start = unopened();
    for (current, refused, last) in [
        (0, false, None),
        (1, false, Some("abortTransaction")),
        (2, true, Some("commitTransaction")),
    ] {
        let (mut store, commands) = Server::holds(&start.row).start().await;
        let parents = vec![foreign(&start)];
        assert_eq!(
            refuse(&start, &mut store, parents, current).await.unwrap(),
            refused
        );
        assert_eq!(
            names(&commands).last().map(String::as_str),
            last,
            "{current}"
        );
    }

    // A refusal that writes nothing or fails is not asked for again.
    let (holds, failing) = (
        || Server::holds(&start.row),
        |update| Server {
            update,
            ..Server::holds(&start.row)
        },
    );
    for (answers, unchanged, asked) in [
        (holds(), false, 2),
        (holds(), true, 1),
        (failing(failure(8000, false)), false, 1),
        (failing(failure(112, true)), false, 5),
    ] {
        let (mut store, commands) = answers.start().await;
        let parents = (0..6).map(|_| match unchanged {
            true => start.start.parents(),
            false => foreign(&start),
        });
        let looks = Looks::current(usize::MAX);
        let _ = refuse_under(&looks, &start, &mut store, parents.collect()).await;
        assert_eq!(looks.count(), asked, "{:?}", names(&commands));
    }

    // A write conflict starts again only after a confirmed abort, and at most five times.
    let conflicting = |abort: Document| Server {
        update: failure(112, true),
        abort,
        ..Server::holds(&start.row)
    };
    let many = || (0..6).map(|_| foreign(&start)).collect();
    let count = |commands: &Commands, name: &str| {
        let sent = names(commands);
        sent.iter().filter(|sent| *sent == name).count()
    };
    let (mut store, commands) = conflicting(accepted()).start().await;
    let refused = refuse(&start, &mut store, many(), usize::MAX).await;
    assert!(matches!(refused, Err(SandboxStoreError::Unavailable(_))));
    // Four confirmed aborts send the command and then close the driver's state. The last is plain.
    assert_eq!(count(&commands, "abortTransaction"), 4 * 2 + 1);
    let (mut store, commands) = conflicting(failure(8000, false)).start().await;
    let refused = refuse(&start, &mut store, many(), usize::MAX).await;
    assert!(matches!(refused, Err(SandboxStoreError::Unavailable(_))));
    assert_eq!(count(&commands, "update"), 1);

    // The parents of a repeated attempt must be those of the first one.
    let mut moved = foreign(&start);
    moved.workspace.revision += 1;
    for second in [moved, start.start.parents()] {
        let (mut store, commands) = conflicting(accepted()).start().await;
        let parents = vec![foreign(&start), second];
        let refused = refuse(&start, &mut store, parents, usize::MAX).await;
        assert!(is_conflict(&refused));
        assert_eq!(count(&commands, "abortTransaction"), 2 + 1);
    }

    // An aborted commit starts again. Any other failure of it is reported.
    let mut unknown = failure(50, false);
    unknown.insert("errorLabels", ["UnknownTransactionCommitResult"]);
    for (commit, commits) in [
        (failure(251, true), Some(5)),
        (failure(8000, false), Some(1)),
        (unknown, None),
    ] {
        let answers = Server {
            commit,
            ..Server::holds(&start.row)
        };
        let (mut store, commands) = answers.start().await;
        let refused = refuse(&start, &mut store, many(), usize::MAX).await;
        assert_eq!(is_conflict(&refused), commits == Some(5));
        assert!(refused.is_err());
        if let Some(commits) = commits {
            assert_eq!(count(&commands, "commitTransaction"), commits);
        }
    }
}

/// The updates of one collection.
fn updates(commands: &Commands, collection: &str) -> Vec<Document> {
    let commands = commands.lock().unwrap();
    let on = |command: &&Document| {
        command
            .get_str("update")
            .is_ok_and(|name| name == collection)
    };
    let first = |command: &Document| {
        let rows = command.get_array("updates").unwrap();
        rows[0].as_document().unwrap().clone()
    };
    commands.iter().filter(on).map(first).collect()
}

#[tokio::test]
async fn a_refusal_fails_the_agent_its_worktree_and_ends_the_lease() {
    let start = unopened();
    let (mut store, commands) = Server::holds(&start.row).start().await;
    assert!(refuse(&start, &mut store, vec![foreign(&start)], 2)
        .await
        .unwrap());
    let written = [
        ("find", "agents"),
        ("find", "agents"),
        ("update", "agents"),
        ("insert", "agent_log"),
        ("update", "worktrees"),
        ("update", "agents"),
    ];
    assert_eq!(steps(&commands), expected(&written));

    let named =
        |command: &&Document| command.get("comment") == Some(&Bson::from("agent.startup_lineage"));
    let read = commands.lock().unwrap().iter().find(named).cloned();
    let filter = read.unwrap().get_document("filter").unwrap().clone();
    let absent = doc! {"$exists": false};
    for field in ["startup_open_payload", "startup_open_provenance", PURGE] {
        assert_eq!(filter.get_document(field).unwrap(), &absent, "{field}");
    }
    assert_eq!(
        filter.get("runtime_attachment").unwrap(),
        &Bson::from(doc! {"$in": [Bson::Null]})
    );

    let agents = updates(&commands, "agents");
    let set = |update: &Document| {
        update
            .get_document("u")
            .unwrap()
            .get_document("$set")
            .unwrap()
            .clone()
    };
    let failed = set(&agents[0]);
    assert_eq!(failed.get_str("status").unwrap(), "failed");
    let selected = agents[0].get_document("q").unwrap();
    let own = startup_write_filter(&start.row, &start.claim).unwrap();
    let text = format!("{selected:?}");
    for (field, value) in &own {
        assert!(
            text.contains(&format!("{field:?}")) && text.contains(&format!("{value:?}")),
            "{field}"
        );
    }
    let worktree = &updates(&commands, "worktrees")[0];
    let status = serialize_to_bson(&WorktreeStatus::Failed).unwrap();
    assert_eq!(set(worktree).get("status"), Some(&status));
    let claimed = doc! {"_id": "wkt_fixture", "status": "creating", "revision": 1_i64};
    assert_eq!(worktree.get_document("q").unwrap(), &claimed);

    // The lease ends with the revision that failed the Agent, and the epoch of its receiver goes.
    let end = agents[1].get_document("u").unwrap();
    let revision = failed.get("revision").unwrap().clone();
    let settled =
        doc! {"operation_id": "start-test", "op_fence": 1_i64, "observation_generation": revision};
    assert_eq!(
        end.get_document("$set")
            .unwrap()
            .get_document(SETTLED)
            .unwrap(),
        &settled
    );
    let gone = end.get_document("$unset").unwrap();
    let keys: Vec<_> = gone.keys().map(String::as_str).collect();
    let fields = [
        "op_lease.op_id",
        "op_lease.op_kind",
        "op_lease.owner_member",
        "op_lease.lease_until_ms",
        "op_lease.deadline_at_ms",
        "op_lease.phase",
        "op_lease.admitted_fence",
        "startup_receiver_epoch",
    ];
    assert_eq!(keys, fields);

    // Every write must match its row.
    let answers = Server {
        update: matched(0),
        ..Server::holds(&start.row)
    };
    let (mut store, commands) = answers.start().await;
    let refused = refuse(&start, &mut store, vec![foreign(&start)], 2).await;
    assert!(is_conflict(&refused));
    assert_eq!(names(&commands).last().unwrap(), "abortTransaction");
}

#[test]
fn a_startup_write_needs_the_row_that_was_read() {
    let start = unopened();
    let filter = startup_write_filter(&start.row, &start.claim).unwrap();
    assert_eq!(filter.get("op_lease"), start.row.get("op_lease"));
    assert_eq!(filter.get("revision"), start.row.get("revision"));
    assert_eq!(filter.get("startup_receiver_epoch"), Some(&Bson::Int64(4)));
    assert_eq!(filter.get_str("status").unwrap(), "starting");
    for field in ["revision", "op_lease"] {
        let mut row = start.row.clone();
        row.remove(field);
        assert!(startup_write_filter(&row, &start.claim).is_err(), "{field}");
    }
}
