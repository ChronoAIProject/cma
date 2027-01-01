use super::{
    agent_log_checkpoint::{checkpoint_work, publication},
    agent_log_conversation::{
        checkpoint, conversed, conversing, holding, mutation, row, turn_completed, with_proof,
        TURN, UPDATE,
    },
    agent_log_legacy_proof::{FixtureReads, LentStore},
    played_server::{aborted, page, refused, sent, uncertain, Server},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        conversation::{
            adoption::PreflightWork,
            checkpoint::{Authority, CheckpointWork},
            conversation_logs, ReplayAuthority, WriterOwnership,
        },
        TransactionLogError,
    },
    conversation_commit::{rules::*, *},
    conversation_receipt_replay::readback::LedgerError,
};
use cma_operation_runner::agent_ownership::member_admission::MemberAdmission;
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::{CommandClaim, InterruptBindReject},
        agent_live_skills::AgentSkillInstallStatus,
        store::{AgentConversationMutation, AgentMessageCheckpoint, SandboxStoreError},
        AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
        AgentUpdateOutcome, TypedFailure,
    },
    AgentId,
};
use mongodb::bson::Timestamp;
use std::sync::Mutex;

const TIME: Timestamp = Timestamp {
    time: 17,
    increment: 3,
};

/// A local lock that names its own end.
struct Lock(LentStore, &'static str);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.step(self.1);
    }
}

impl ConversationCommitPort for LentStore {
    type Reads = FixtureReads;

    fn checkpoint_work(&self) -> CheckpointWork<'_, Self, FixtureReads> {
        checkpoint_work(self)
    }

    fn adoption_work(&self) -> (bool, PreflightWork<Self>) {
        self.effect("adoption");
        let work = PreflightWork {
            sequence_interrupt: |_, _, _| None,
            require_owner: |store: &Self, _, _| Box::pin(async move { store.step("owner") }),
        };
        (false, work)
    }

    fn writer_ownership(&self) -> WriterOwnership<Self> {
        WriterOwnership {
            owned: self.owned,
            fence: |store: &Self, _, _| Box::pin(async move { store.step("fence") }),
        }
    }

    fn ledger_error(&self) -> LedgerError {
        |error| SandboxStoreError::Corrupt(format!("command: {error}"))
    }

    fn member_admission(&self) -> Option<&MemberAdmission> {
        None
    }

    fn owner_member(&self, _: &AgentId) -> Option<String> {
        None
    }

    fn prepare_log<'a>(&'a self, _: &'a AgentId) -> BoxFuture<'a, ()> {
        Box::pin(async {
            let _ = self.step("prepared");
        })
    }

    fn lock_writer<'a, 's: 'a>(&'s self, _: &'a AgentId) -> BoxFuture<'a, Held<'s>> {
        Box::pin(async {
            let _ = self.step("writer held");
            Box::new(Lock(self.clone(), "writer free")) as Held<'s>
        })
    }

    fn lock_platform<'a, 's: 'a>(
        &'s self,
        _: &'a AgentConversationMutation,
    ) -> BoxFuture<'a, Held<'s>> {
        Box::pin(async {
            let _ = self.step("platform held");
            Box::new(Lock(self.clone(), "platform free")) as Held<'s>
        })
    }

    fn announce(&self, stored: StoredChange<'_>) {
        assert_eq!(stored.previous_revision + 1, stored.agent.revision);
        assert!(!stored.logs.is_empty());
        let ends = |entry: &AgentLogEntry| matches!(entry.kind, AgentLogKind::TurnCompleted { .. });
        assert_eq!(stored.ended, stored.logs.iter().find(|entry| ends(entry)));
        self.effect(stored.writer);
        let _ = self.step(stored.confirmation);
    }
}

/// The turn of the Agent is completed with one entry.
fn change() -> AgentConversationMutation {
    mutation(conversing(5), vec![turn_completed()])
}

/// Play the Agent and its proved log for each attempt that reaches publication.
fn prepared(server: &Server, attempts: usize) {
    server.lock().unwrap().finds.clear();
    for _ in 0..attempts {
        let row = with_proof(row(4), server);
        let mut script = server.lock().unwrap();
        script.find("agents", page(vec![row]));
        script.find("agent_log", page(vec![]));
    }
}

fn count(steps: &[String], name: &str) -> usize {
    steps.iter().filter(|step| *step == name).count()
}

async fn write(
    store: &LentStore,
    server: &Server,
) -> (Result<Vec<AgentLogEntry>, SandboxStoreError>, Vec<String>) {
    let result = commit_conversation(store, change()).await;
    (result, sent(server))
}

/// Store a checkpoint of the fourth entry, or the publication of the fifth one.
async fn store_checkpoint(
    store: &LentStore,
    server: &Server,
    authority: Authority,
    publishes: bool,
) -> (Result<AgentUpdateOutcome, SandboxStoreError>, Vec<String>) {
    let (mutation, next) = if publishes {
        let (change, next) = publication(true);
        (Some(change), next)
    } else {
        (None, quiet())
    };
    let commit = CheckpointCommit {
        current: conversing(4),
        previous: None,
        next,
        mutation,
        authority,
    };
    let result = commit_checkpoint(store, commit).await;
    (result, sent(server))
}

/// A checkpoint without an entry.
fn quiet() -> AgentMessageCheckpoint {
    checkpoint(&conversing(4), UPDATE)
}

const COMMITTED: [&str; 18] = [
    "prepared lent",
    "writer held lent",
    "platform held lent",
    "aggregate",
    "find agents",
    "running work lent",
    "first message lent",
    "find agent_log",
    "find agent_log",
    "budget lent",
    "command lent",
    "update agents",
    "insert agent_log",
    "suggestions lent",
    "commitTransaction",
    "committed lent",
    "platform free lent",
    "writer free lent",
];

#[tokio::test]
async fn a_conversation_is_committed_in_one_order() {
    let (mut store, server) = LentStore::played(true).await;
    prepared(&server, 1);
    let (result, steps) = write(&store, &server).await;
    assert_eq!(result.unwrap(), conversation_logs(&change()).unwrap());
    assert_eq!(steps, COMMITTED);
    assert!(store.effects().contains(&"conversation"));

    // A refused step ends the write. Its transaction is aborted under both locks, and nobody is told.
    store.refusal = Some(("budget", || SandboxStoreError::NotFound.into()));
    prepared(&server, 1);
    let (result, steps) = write(&store, &server).await;
    assert_eq!(result, Err(SandboxStoreError::NotFound));
    assert_eq!(steps[..10], COMMITTED[..10]);
    let rest = ["abortTransaction", "platform free lent", "writer free lent"];
    assert_eq!(steps[10..], rest);
}

#[tokio::test]
async fn only_a_failure_without_a_write_starts_again() {
    let (store, server) = LentStore::played(true).await;
    // The start, a write or the commit of the first attempt was aborted by the server.
    for place in ["start", "update", "commit"] {
        prepared(&server, if place == "start" { 1 } else { 2 });
        let mut script = server.lock().unwrap();
        match place {
            "start" => script.starts.push_back(aborted()),
            "update" => script.updates.push_back(aborted()),
            _ => script.commits.push_back(aborted()),
        }
        drop(script);
        let (result, steps) = write(&store, &server).await;
        assert!(result.is_ok(), "{place}: {result:?}");
        let commits = if place == "commit" { 2 } else { 1 };
        assert_eq!(count(&steps, "commitTransaction"), commits, "{place}");
        assert_eq!(count(&steps, "aggregate"), 2, "{place}");
        let writes = if place == "start" { 1 } else { 2 };
        assert_eq!(count(&steps, "update agents"), writes, "{place}");
        assert_eq!(count(&steps, "insert agent_log"), commits, "{place}");
        assert_eq!(count(&steps, "committed lent"), 1, "{place}");
        // A conversation keeps its locks over all attempts.
        assert_eq!(steps[..3], COMMITTED[..3]);
        assert_eq!(steps[steps.len() - 2..], COMMITTED[16..]);
        for lock in [
            "writer held lent",
            "platform held lent",
            "platform free lent",
            "writer free lent",
        ] {
            assert_eq!(count(&steps, lock), 1, "{place}");
        }
    }
    // Every other failure ends the write at its first attempt.
    for place in ["start", "update", "commit"] {
        prepared(&server, usize::from(place != "start"));
        let mut script = server.lock().unwrap();
        match place {
            "start" => script.starts.push_back(refused()),
            "update" => script.updates.push_back(refused()),
            _ => script.commits.push_back(refused()),
        }
        drop(script);
        let (result, steps) = write(&store, &server).await;
        let lost = matches!(result, Err(SandboxStoreError::Unavailable(_)));
        assert!(lost, "{place}: {result:?}");
        assert_eq!(count(&steps, "aggregate"), 1, "{place}");
        assert_eq!(count(&steps, "committed lent"), 0, "{place}");
    }
    // The attempts are bounded, and the caller may read again.
    server
        .lock()
        .unwrap()
        .starts
        .extend([(); 5].map(|()| aborted()));
    let (result, steps) = write(&store, &server).await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(count(&steps, "aggregate"), 5);
}

#[tokio::test]
async fn each_end_has_its_answer() {
    for (checkpoint, unavailable, unpublished) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
        (false, false, false),
    ] {
        assert_eq!(names_unpublished(checkpoint, unavailable), unpublished);
    }
    let (mut store, server) = LentStore::played(true).await;
    // Only a checkpoint says that it was not stored, and only before its commit was sent.
    server.lock().unwrap().starts.push_back(refused());
    let (result, _) = store_checkpoint(&store, &server, Authority::Live, false).await;
    assert!(matches!(
        result,
        Err(SandboxStoreError::AgentMessageUpdateUnpublished(_))
    ));
    server.lock().unwrap().starts.push_back(refused());
    let (result, _) = write(&store, &server).await;
    assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    server.lock().unwrap().find("agents", page(vec![row(4)]));
    server.lock().unwrap().commits.push_back(refused());
    let (result, steps) = store_checkpoint(&store, &server, Authority::Live, false).await;
    assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    assert_eq!(count(&steps, "commitTransaction"), 1);
    // A refusal keeps its name, and an unavailable step is no refusal.
    let refusals: [(fn() -> TransactionLogError, _); 2] = [
        (
            || SandboxStoreError::NotFound.into(),
            SandboxStoreError::NotFound,
        ),
        (
            || SandboxStoreError::Unavailable("busy".into()).into(),
            SandboxStoreError::AgentMessageUpdateUnpublished("busy".into()),
        ),
    ];
    for (refusal, expected) in refusals {
        store.refusal = Some(("source", refusal));
        server.lock().unwrap().find("agents", page(vec![row(4)]));
        let (result, steps) = store_checkpoint(&store, &server, Authority::Live, false).await;
        assert_eq!(result, Err(expected));
        assert_eq!(count(&steps, "commitTransaction"), 0);
    }
}

#[tokio::test]
async fn an_unknown_commit_is_read_back_and_never_written_again() {
    let (store, server) = LentStore::played(true).await;
    let lost = |server: &Server, time| {
        prepared(server, 1);
        let mut script = server.lock().unwrap();
        script.time = time;
        script.commits.extend([(); 40].map(|()| uncertain()));
    };
    let stored = conversation_logs(&change()).unwrap();
    for found in [true, false] {
        lost(&server, Some(TIME));
        let mut script = server.lock().unwrap();
        if found {
            let mut published = row(5);
            published.insert("revision", i64::try_from(change().agent.revision).unwrap());
            let after = || page(vec![published.clone()]);
            script.find("agents", after());
            script.find("agents", after());
            let rows = conversed(&conversing(4)).into_iter().chain(stored.clone());
            let rows = rows.map(|entry| log_document(&entry).unwrap()).collect();
            script.find("agent_log", page(rows));
        }
        drop(script);
        let (result, steps) = write(&store, &server).await;
        assert_eq!(count(&steps, "aggregate"), 1);
        assert_eq!(count(&steps, "insert agent_log"), 1);
        assert_eq!(count(&steps, "committed lent"), 0);
        assert_eq!(
            count(&steps, "reconciled lent"),
            usize::from(found),
            "{result:?}, {steps:?}"
        );
        // The caller waits under both locks.
        assert_eq!(steps[steps.len() - 2..], COMMITTED[16..]);
        match result {
            Ok(logs) => assert!(found && logs == stored),
            Err(SandboxStoreError::Unavailable(detail)) => {
                assert!(!found && detail.contains("agent conversation commit remained unknown"));
            }
            Err(error) => panic!("{error}"),
        }
        server.lock().unwrap().commits.clear();
    }
    // Without the time of the transaction nothing proves the answer, and nothing is read.
    lost(&server, None);
    let (result, steps) = write(&store, &server).await;
    let Err(SandboxStoreError::Unavailable(detail)) = result else {
        panic!("an unknown commit has no answer");
    };
    assert!(detail.contains("remained unknown without an operation time"));
    assert_eq!(count(&steps, "find agents"), 1);
    server.lock().unwrap().commits.clear();

    // A checkpoint keeps the locks of its last attempt as well.
    for found in [true, false] {
        lost(&server, Some(TIME));
        let mut script = server.lock().unwrap();
        script.finds.clear();
        script.find("agents", page(vec![row(4)]));
        if found {
            for _ in 0..2 {
                script.find("agents", page(vec![holding(row(4), &quiet())]));
            }
        }
        drop(script);
        let (result, steps) = store_checkpoint(&store, &server, Authority::Live, false).await;
        assert_eq!(result.is_ok(), found, "{result:?}");
        assert_eq!(steps.last().unwrap(), "writer free lent");
        // A checkpoint without an entry tells nobody.
        assert_eq!(count(&steps, "reconciled lent"), 0);
        server.lock().unwrap().commits.clear();
    }
}

#[tokio::test]
async fn a_checkpoint_takes_its_locks_for_every_attempt() {
    let (store, server) = LentStore::played(true).await;
    for _ in 0..2 {
        server.lock().unwrap().find("agents", page(vec![row(4)]));
    }
    server.lock().unwrap().commits.push_back(aborted());
    let (result, steps) = store_checkpoint(&store, &server, Authority::Live, false).await;
    assert_eq!(result.unwrap(), quiet().outcome);
    let attempt = [
        "writer held lent",
        "aggregate",
        "find agents",
        "source lent",
        "commitTransaction",
        "writer free lent",
    ];
    assert_eq!(steps, [attempt, attempt].concat());
}

#[tokio::test]
async fn a_checkpoint_announces_its_entries_once() {
    for attempts in [1, 2] {
        let (store, server) = LentStore::played(true).await;
        prepared(&server, attempts);
        if attempts == 2 {
            server.lock().unwrap().commits.push_back(aborted());
        }

        let (result, steps) = store_checkpoint(&store, &server, Authority::Live, true).await;
        assert_eq!(result.unwrap(), publication(true).1.outcome);
        assert_eq!(count(&steps, "committed lent"), 1);
        assert_eq!(
            store
                .effects()
                .iter()
                .filter(|&&effect| effect == "message_checkpoint")
                .count(),
            1
        );

        let write = [
            "writer held lent",
            "platform held lent",
            "insert agent_log",
            "commitTransaction",
        ];
        let release = ["writer free lent", "platform free lent"];
        let mut expected = Vec::new();
        if attempts == 2 {
            expected.extend(write);
            expected.extend(release);
        }
        expected.extend(write);
        expected.push("committed lent");
        expected.extend(release);
        let observed: Vec<_> = steps
            .iter()
            .map(String::as_str)
            .filter(|step| expected.contains(step))
            .collect();
        assert_eq!(observed, expected);
    }
}

#[tokio::test]
async fn only_the_live_recorder_adopts_segments() {
    assert!(checkpoint_adopts(&Authority::Live, true));
    assert!(!checkpoint_adopts(&Authority::Live, false));
    assert!(!checkpoint_adopts(&Authority::StaleTurn, true));
    let (store, server) = LentStore::played(true).await;
    for (authority, publishes, adopts) in [
        (Authority::Live, true, true),
        (Authority::Live, false, false),
        (Authority::StaleTurn, true, false),
    ] {
        prepared(&server, usize::from(publishes));
        if !adopts {
            // A quiet update reads its checkpoint row. A stale-turn write reads
            // that row first and then reads the Agent for its publication again.
            let mut script = server.lock().unwrap();
            script
                .finds
                .entry("agents")
                .or_default()
                .push_front(page(vec![row(4)]));
        }
        let (result, steps) = store_checkpoint(&store, &server, authority, publishes).await;
        assert!(result.is_ok(), "{result:?}, {steps:?}");
        assert_eq!(count(&steps, "commitTransaction"), 1);
        assert_eq!(count(&steps, "insert agent_log"), usize::from(publishes));
        assert_eq!(store.effects().contains(&"adoption"), adopts);
    }
}

#[tokio::test]
async fn a_quiet_checkpoint_is_fenced_after_its_step() {
    assert!(fenced_after(false) && !fenced_after(true));
    let (mut store, server) = LentStore::played(true).await;
    // Members own Agents here, and this writer has no token. Only the quiet checkpoint asks for it.
    store.owned = true;
    for (publishes, stored) in [(false, false), (true, true)] {
        prepared(&server, 1);
        let (result, steps) = store_checkpoint(&store, &server, Authority::Live, publishes).await;
        assert_eq!(result.is_ok(), stored, "{result:?}");
        assert_eq!(count(&steps, "commitTransaction"), usize::from(stored));
    }
}

#[tokio::test]
async fn an_answer_without_an_owner_needs_no_proof() {
    for (expected, owned) in [(true, false), (false, true), (true, true)] {
        assert!(answer_needs_proof(expected, owned));
    }
    assert!(!answer_needs_proof(false, false));
    let (store, server) = LentStore::played(true).await;
    let (agent, next) = (conversing(4), quiet());
    let free = prove_writer(&store, &agent.id, None, None, &next).await;
    assert_eq!((free, sent(&server).len()), (Ok(()), 0));

    // A proof starts again after an aborted read, and nothing of it is committed.
    let authority = Some(ReplayAuthority {
        expected: &agent,
        capacity: false,
        repair_anchor: false,
    });
    let held = || page(vec![holding(row(4), &next)]);
    for (rows, expected) in [
        (vec![aborted(), held()], Ok(())),
        (vec![page(vec![row(4)])], Err(SandboxStoreError::Conflict)),
    ] {
        let reads = rows.len();
        for answer in rows {
            server.lock().unwrap().find("agents", answer);
        }
        let proved = prove_writer(&store, &agent.id, authority, None, &next).await;
        assert_eq!(proved, expected);
        let steps = sent(&server);
        assert_eq!(count(&steps, "find agents"), reads);
        assert_eq!(count(&steps, "commitTransaction"), 0);
    }
}

fn claimed() -> AgentConversationMutation {
    let mut change = change();
    change.command_claim = Some(CommandClaim {
        agent_id: change.agent.id.clone(),
        command_id: AgentCommandId("command".into()),
        holder: "manager".into(),
        fence: 1,
    });
    change
}

#[tokio::test]
async fn a_write_ends_with_its_queue() {
    assert!(queue_open(None) && queue_open(Some(1)));
    assert!(!queue_open(Some(0)) && !queue_open(Some(-1)));
    let (store, server) = LentStore::played(true).await;
    // The queue has given up this command. Nothing is locked, read or written.
    let past = "2000-01-01T00:00:00Z";
    InterruptBindReject::observe("command", past, async {
        let result = commit_conversation(&store, claimed()).await;
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        assert!(sent(&server).is_empty());
        let first = InterruptBindReject::first("command").unwrap();
        assert_eq!(first.0, InterruptBindReject::QueueExpired);
        // A write without a claim has no queue that ends.
        prepared(&server, 1);
        assert!(write(&store, &server).await.0.is_ok());
    })
    .await;
}

#[tokio::test]
async fn a_failed_attempt_is_counted_where_it_failed() {
    let (mut store, server) = LentStore::played(true).await;
    store.refusal = Some(("budget", || SandboxStoreError::NotFound.into()));
    let later = "2099-01-01T00:00:00Z";
    InterruptBindReject::observe("command", later, async {
        // A driver error is no refusal of this command.
        server.lock().unwrap().starts.push_back(refused());
        assert!(write(&store, &server).await.0.is_err());
        assert_eq!(InterruptBindReject::first("command"), None);
        prepared(&server, 1);
        assert!(write(&store, &server).await.0.is_err());
        let first = InterruptBindReject::first("command").unwrap();
        assert_eq!(first.0, InterruptBindReject::Publication);
    })
    .await;
}

#[test]
fn only_an_attempt_that_goes_on_is_counted() {
    use FailedAt::{Commit, Opening, Refused, Writing};
    for at in [Opening, Writing, Refused, Commit] {
        assert_eq!(counted_retry(at, false), None);
        let counted = match at {
            Opening => CountedRetry::Unavailable,
            _ => CountedRetry::Conflict,
        };
        assert_eq!(counted_retry(at, true), Some(counted));
    }
}

#[test]
fn a_setup_is_named_only_in_its_first_turn() {
    let turn = SetupTurn {
        onboarding: true,
        setup: true,
        first: Some(TURN),
        active: Some(TURN),
        starts: true,
    };
    assert!(starts_setup(turn));
    let [mut plain, mut other, mut later, mut idle, mut running] = [turn; 5];
    plain.onboarding = false;
    other.setup = false;
    later.active = Some(TURN + 1);
    idle.active = None;
    running.starts = false;
    for turn in [plain, other, later, idle, running] {
        assert!(!starts_setup(turn));
    }
    assert_eq!(writer_name(&change()), "conversation");
}

#[test]
fn only_the_first_end_of_a_turn_is_announced() {
    let title = AgentLogKind::TitleSet {
        title: "Title".into(),
        source: "generated".into(),
    };
    let failed = AgentLogKind::TurnFailed {
        turn_sequence: TURN,
        failure: TypedFailure {
            class: "runtime".into(),
            detail: "stopped".into(),
        },
    };
    let interrupted = AgentLogKind::TurnInterrupted {
        turn_sequence: TURN,
    };
    let stored =
        |kinds: Vec<AgentLogKind>| conversation_logs(&mutation(conversing(5), kinds)).unwrap();
    let quiet = stored(vec![title.clone()]);
    assert_eq!(ended_turn(&quiet), None);
    assert_eq!(ended_turn(&[]), None);
    for end in [turn_completed(), failed.clone(), interrupted] {
        let logs = stored(vec![title.clone(), end, failed.clone(), turn_completed()]);
        assert_eq!(ended_turn(&logs), Some(&logs[1]));
    }
}

#[tokio::test]
async fn a_full_log_takes_the_next_smaller_settlement() {
    use SandboxStoreError::{AgentLogCapacityExceeded, Conflict, NotFound};
    assert!(settles_smaller(SettlementEnd::Full));
    assert!(!settles_smaller(SettlementEnd::Stored));
    assert!(!settles_smaller(SettlementEnd::Refused));
    let stored = || Ok(quiet().outcome);
    // The answers to the forms 3, 2 and 1. There is no form below 1.
    for (answers, tried, expected) in [
        (vec![stored()], vec![3], stored()),
        (
            vec![Err(AgentLogCapacityExceeded), stored()],
            vec![3, 2],
            stored(),
        ),
        (
            vec![Err(AgentLogCapacityExceeded), Err(Conflict)],
            vec![3, 2],
            Err(Conflict),
        ),
        (
            vec![Err(AgentLogCapacityExceeded); 3],
            vec![3, 2, 1],
            Err(AgentLogCapacityExceeded),
        ),
    ] {
        let (answers, forms) = (Mutex::new(answers.into_iter()), Mutex::new(Vec::new()));
        let commit = |form: &u8| {
            forms.lock().unwrap().push(*form);
            let answer = answers.lock().unwrap().next().unwrap();
            Box::pin(async { answer }) as BoxFuture<'static, _>
        };
        let smaller = |form: &u8| Ok((*form > 1).then(|| form - 1));
        assert_eq!(settle_within(3, commit, smaller).await, expected);
        assert_eq!(forms.into_inner().unwrap(), tried);
    }
    // A form that cannot be made ends the settlement with its own error.
    let full = |_: &u8| Box::pin(async { Err(AgentLogCapacityExceeded) }) as BoxFuture<'static, _>;
    assert_eq!(
        settle_within(3, full, |_| Err(NotFound)).await,
        Err(NotFound)
    );
}

#[test]
fn three_operations_are_named_after_an_aborted_write() {
    let title = |source: &str| AgentLogKind::TitleSet {
        title: "Title".into(),
        source: source.into(),
    };
    let skill = |status| AgentLogKind::SkillInstallationChanged {
        skill_id: "skill".into(),
        status,
    };
    let sends = |operation, state| AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 5,
        operation,
        state,
    };
    let settings = AgentOperationKind::UpdateSettings;
    for (kind, name) in [
        (title("owner_override"), Some("rename")),
        (title("runtime"), None),
        (
            skill(AgentSkillInstallStatus::Pending),
            Some("skill_install"),
        ),
        (
            sends(settings, AgentOperationDelivery::DispatchFenced),
            Some("settings"),
        ),
        (turn_completed(), None),
    ] {
        assert_eq!(conflicting_operation(&[kind.clone()]), name);
        // Only a write of this one entry is named.
        assert_eq!(conflicting_operation(&[kind, turn_completed()]), None);
    }
}
