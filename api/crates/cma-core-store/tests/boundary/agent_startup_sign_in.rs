use super::{
    agent_startup_application::{notice_steps, sign_in_rows},
    agent_startup_lineage::Server,
    agent_startup_projection::{expected, steps, trigger_binding, StartedStore, AT},
    agent_startup_reservation::{custody, reserving, Looks, Reserving},
    command_row_authority::command,
    scripted_server::{accepted, failure, matched, names, Commands},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        startup_failure::{
            claim::{StartupCustody, StartupHierarchy},
            notice::{
                evidence::rules::{NoticeNumber, NumbersRefusal, StoredNotice},
                publication::{record_sign_in_complete, rules::*},
                NOTICE,
            },
        },
        transaction_scope::TransactionScope,
    },
    sandbox_storage::agent_records::agent_document,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::{
    profiles::{content_digest, ModelAccess},
    sandbox::{
        lifecycle::{OpExecPhase, SandboxStatus},
        store::SandboxStoreError,
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, FirstMessageDelivery, FirstMessageRecord,
        SandboxSignInState,
    },
};
use layer3_adapter::wire::v4::OpenAgentSignInNotice;
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};
use std::time::Duration;
use tokio::time::Instant;

const URL: &str = "https://example.test/sign-in";

/// A startup whose Open runs in a Sandbox with the credentials of its owner.
fn opening() -> Reserving {
    let mut start = reserving();
    start.context.lease.phase = OpExecPhase::Executing;
    start.claim.lease = start.context.lease.clone();
    let sandbox = &mut start.claim.sandbox;
    sandbox.status = SandboxStatus::Active;
    sandbox.profile.content.model_access = ModelAccess::OwnCredentials;
    let lease = serialize_to_bson(&start.context.lease).unwrap();
    start.row.insert("op_lease", lease);
    start
}

/// The row of this startup after its owner or its notice changed the Agent.
fn changed(start: &Reserving, change: impl FnOnce(&mut Agent)) -> Document {
    let mut agent = start.claim.agent.clone();
    agent.revision += 1;
    agent.updated_at = AT.into();
    change(&mut agent);
    let mut row = start.row.clone();
    row.extend(agent_document(&agent).unwrap());
    row
}

fn kind() -> AgentLogKind {
    AgentLogKind::SignInRequired {
        url: URL.into(),
        code: Some("code".into()),
        message: None,
    }
}

/// The row and the log of this startup after its notice.
fn noticed(start: &Reserving) -> (Document, Document) {
    let mut row = changed(start, |agent| agent.conversation.last_seq += 1);
    let open = custody(&start.claim, &start.context);
    let open = open
        .bind_open_pin(&start.row, &open.reservation().unwrap())
        .unwrap();
    let revision = start.claim.agent.revision as i64;
    let notice = doc! {
        "operation_id": "start-test", "originating_fence": 1_i64,
        "open_payload_sha256": open.get_str("open_payload_sha256").unwrap(),
        "notice_sha256": content_digest(&kind()).unwrap(),
        "prior_revision": revision, "revision": revision + 1, "log_head": 2_i64,
    };
    row.insert(NOTICE, notice);
    (row, recorded(start, 2))
}

/// The creation of this Agent, or the row that its owner wrote after it at this position.
fn earlier(start: &Reserving, seq: u64) -> AgentLogEntry {
    if seq == 1 {
        return start.created.clone();
    }
    AgentLogEntry {
        seq,
        kind: AgentLogKind::TitleSet {
            title: "renamed".into(),
            source: "owner_override".into(),
        },
        ..start.created.clone()
    }
}

/// The log row of the notice at this position.
fn recorded(start: &Reserving, seq: u64) -> Document {
    let entry = AgentLogEntry {
        agent_id: start.claim.agent.id.clone(),
        seq,
        appended_at: AT.into(),
        kind: kind(),
    };
    log_document(&entry).unwrap()
}

fn waiting(start: &Reserving, state: SandboxSignInState) -> StartupHierarchy {
    let mut parents = start.parents();
    parents.sandbox.credential.sign_in = state;
    parents
}

struct Seen {
    answer: Result<Confirmed<()>, SandboxStoreError>,
    effects: Vec<&'static str>,
    commands: Commands,
}

impl Seen {
    fn last(&self) -> Option<String> {
        names(&self.commands).last().cloned()
    }
    fn count(&self, name: &str) -> usize {
        let sent = names(&self.commands);
        sent.iter().filter(|sent| *sent == name).count()
    }
}

/// Publish the notice of this startup while its operation answers as current this often.
async fn publish(
    start: &Reserving,
    server: Server,
    parents: StartupHierarchy,
    current: usize,
    prepare: impl FnOnce(&mut StartedStore),
) -> Seen {
    publish_under(&Looks::current(current), start, server, parents, prepare).await
}

async fn publish_under(
    looks: &Looks,
    start: &Reserving,
    server: Server,
    parents: StartupHierarchy,
    prepare: impl FnOnce(&mut StartedStore),
) -> Seen {
    let head = server.row.as_ref().unwrap().get_i64("last_seq").unwrap();
    let (mut store, commands) = server.start().await;
    store.entries = (1..=head as u64).map(|seq| earlier(start, seq)).collect();
    let copies = (0..6).map(|_| StartupHierarchy {
        sandbox: parents.sandbox.clone(),
        sandbox_fence: parents.sandbox_fence,
        workspace: parents.workspace.clone(),
        workspace_fence: parents.workspace_fence,
        worktree: parents.worktree.clone(),
    });
    store.parents.lock().unwrap().extend(copies);
    prepare(&mut store);
    let scope_is_current = || looks.look();
    let custody = StartupCustody {
        scope_is_current: &scope_is_current,
        ..custody(&start.claim, &start.context)
    };
    let notice = OpenAgentSignInNotice {
        url: URL.into(),
        code: Some("code".into()),
        message: None,
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    // The application runs it on another task.
    fn sendable<T: Send>(value: T) -> T {
        value
    }
    let lent = notice_steps();
    let answer = sendable(custody.publish_notice(store.logs(), &lent, &notice, deadline)).await;
    Seen {
        answer,
        effects: store.base.effects(),
        commands,
    }
}

/// The updates of one collection.
fn updates(commands: &Commands, collection: &str) -> Vec<Document> {
    let commands = commands.lock().unwrap();
    let on = |command: &&Document| command.get_str("update").is_ok_and(|on| on == collection);
    let first = |command: &Document| {
        let rows = command.get_array("updates").unwrap();
        rows[0].as_document().unwrap().clone()
    };
    commands.iter().filter(on).map(first).collect()
}

fn set(update: &Document) -> Document {
    let update = update.get_document("u").unwrap();
    update.get_document("$set").unwrap().clone()
}

#[tokio::test]
async fn a_notice_is_written_with_the_state_of_its_sandbox() {
    let start = opening();
    let server = Server::holds(&start.row);
    let seen = publish(&start, server, start.parents(), 9, |_| {}).await;
    assert_eq!(seen.answer, Ok(Confirmed::Applied(())));
    let written = [
        ("find", "agents"),
        ("find", "agents"),
        ("update", "sandboxes"),
        ("update", "agents"),
        ("insert", "agent_log"),
    ];
    assert_eq!(steps(&seen.commands), expected(&written));
    let effects = [
        "startup_open_notice",
        "binding",
        "parents",
        "fence",
        "pin",
        "usage",
        "scan",
    ];
    assert_eq!(seen.effects, effects);

    let sandbox = &updates(&seen.commands, "sandboxes")[0];
    let revision = start.claim.sandbox.revision as i64;
    let own = doc! {
        "_id": "sbx_lifecycle", "revision": revision, "status": "active",
        "ledger_maintenance": {"$exists": false},
    };
    assert_eq!(sandbox.get_document("q").unwrap(), &own);
    let record = set(sandbox).get_document("record").unwrap().clone();
    let credential = record.get_document("credential").unwrap();
    let required = serialize_to_bson(&SandboxSignInState::Required).unwrap();
    assert_eq!(credential.get("sign_in"), Some(&required));

    let agent = &updates(&seen.commands, "agents")[0];
    let revision = start.claim.agent.revision as i64;
    assert_eq!(
        agent.get_document("q").unwrap().get("revision"),
        Some(&Bson::Int64(revision))
    );
    let (row, _) = noticed(&start);
    assert_eq!(set(agent).get(NOTICE), row.get(NOTICE));
    assert_eq!(set(agent).get("last_seq"), Some(&Bson::Int64(2)));

    // A Sandbox that waits already is not written again.
    let server = Server::holds(&start.row);
    let parents = waiting(&start, SandboxSignInState::Required);
    let seen = publish(&start, server, parents, 9, |_| {}).await;
    assert_eq!(seen.answer, Ok(Confirmed::Applied(())));
    assert!(updates(&seen.commands, "sandboxes").is_empty());
    assert!(!seen.effects.contains(&"usage"));

    let server = Server {
        update: matched(0),
        ..Server::holds(&start.row)
    };
    let seen = publish(&start, server, start.parents(), 9, |_| {}).await;
    assert_eq!(seen.answer, Err(SandboxStoreError::Conflict));
    assert_eq!(seen.last().unwrap(), "abortTransaction");
}

#[tokio::test]
async fn a_startup_repeats_only_its_own_notice() {
    let notice = StoredNotice {
        operation: Some("own"),
        payload: Some("open"),
        prior: Some(7),
        origin: Some(2),
        revision: Some(8),
        position: Some(4),
    };
    let replay = |notice| notice_replay(Some(&notice), "own", 2, "open", 8);
    assert_eq!(notice_replay(None, "own", 2, "open", 8), NoticeReplay::New);
    assert_eq!(replay(notice), NoticeReplay::Replay);
    let unreadable = NoticeReplay::Unreadable;
    let cases: [(StoredNotice<'_>, NoticeReplay); 10] = [
        (
            StoredNotice {
                operation: Some("other"),
                ..notice
            },
            NoticeReplay::New,
        ),
        (
            StoredNotice {
                operation: None,
                ..notice
            },
            unreadable(NoticeField::Operation),
        ),
        (
            StoredNotice {
                revision: None,
                prior: None,
                ..notice
            },
            unreadable(NoticeField::Revision),
        ),
        (
            StoredNotice {
                prior: None,
                ..notice
            },
            unreadable(NoticeField::Prior),
        ),
        (
            StoredNotice {
                payload: Some("next"),
                ..notice
            },
            NoticeReplay::Conflict,
        ),
        (
            StoredNotice {
                payload: None,
                ..notice
            },
            NoticeReplay::Conflict,
        ),
        (
            StoredNotice {
                origin: Some(3),
                ..notice
            },
            NoticeReplay::Conflict,
        ),
        (
            StoredNotice {
                prior: Some(6),
                ..notice
            },
            NoticeReplay::Conflict,
        ),
        (
            StoredNotice {
                prior: Some(8),
                revision: Some(9),
                ..notice
            },
            NoticeReplay::Conflict,
        ),
        (
            StoredNotice {
                prior: Some(i64::MAX),
                ..notice
            },
            NoticeReplay::Conflict,
        ),
    ];
    for (index, (notice, answer)) in cases.into_iter().enumerate() {
        assert_eq!(replay(notice), answer, "case {index}");
    }
    let large = i64::MAX as u64 + 1;
    let refused = notice_replay(Some(&notice), "own", large, "open", 8);
    assert_eq!(refused, NoticeReplay::TooLarge(NoticeNumber::Origin(large)));

    // The notice of an earlier operation is replaced. A damaged one is corrupt.
    let start = opening();
    let mut row = start.row.clone();
    row.insert(NOTICE, doc! {"operation_id": "other"});
    let server = Server::holds(&row);
    let seen = publish(&start, server, start.parents(), 9, |_| {}).await;
    assert_eq!(seen.answer, Ok(Confirmed::Applied(())));
    for damaged in [
        Bson::Null,
        Bson::Document(doc! {}),
        Bson::Document(doc! {"operation_id": "start-test"}),
        Bson::Document(doc! {"operation_id": "start-test", "revision": 2_i64}),
    ] {
        row.insert(NOTICE, damaged);
        let server = Server::holds(&row);
        let seen = publish(&start, server, start.parents(), 9, |_| {}).await;
        assert!(matches!(seen.answer, Err(SandboxStoreError::Corrupt(_))));
    }
}

#[tokio::test]
async fn a_repeated_notice_needs_its_waiting_sandbox_and_its_row() {
    assert_eq!(replay_step(true, None), ReplayStep::ReadLog);
    assert_eq!(replay_step(true, Some(true)), ReplayStep::Replayed);
    assert_eq!(replay_step(true, Some(false)), ReplayStep::Conflict);
    for recorded in [None, Some(true), Some(false)] {
        assert_eq!(replay_step(false, recorded), ReplayStep::Conflict);
    }

    let start = opening();
    let (row, log) = noticed(&start);
    let read = |seen: &Seen| {
        let steps = steps(&seen.commands);
        steps.iter().filter(|(_, on)| on == "agent_log").count()
    };
    for (state, log, answer, reads) in [
        (
            SandboxSignInState::Required,
            Some(log.clone()),
            Ok(Confirmed::Replayed(())),
            1,
        ),
        (
            SandboxSignInState::Required,
            None,
            Err(SandboxStoreError::Conflict),
            1,
        ),
        (
            SandboxSignInState::Complete,
            Some(log.clone()),
            Err(SandboxStoreError::Conflict),
            0,
        ),
        (
            SandboxSignInState::NotRequired,
            Some(log),
            Err(SandboxStoreError::Conflict),
            0,
        ),
    ] {
        let server = Server {
            log,
            ..Server::holds(&row)
        };
        let seen = publish(&start, server, waiting(&start, state), 9, |_| {}).await;
        assert_eq!((&seen.answer, read(&seen)), (&answer, reads));
        assert_eq!(seen.count("update"), 0);
    }
}

#[tokio::test]
async fn only_the_revision_of_a_workspace_may_advance() {
    for (held, same, follows) in [
        (4, true, true),
        (3, true, true),
        (4, false, false),
        (3, false, false),
    ] {
        assert_eq!(workspace_follows(held, 3, || same), follows);
    }
    assert!(!workspace_follows(2, 3, || panic!(
        "an older Workspace is not compared"
    )));

    let start = opening();
    let changes: [(fn(&mut StartupHierarchy), bool); 7] = [
        (|held| held.workspace.revision += 1, true),
        (|held| held.workspace.revision -= 1, false),
        (|held| held.workspace.name = "other".into(), false),
        (|held| held.worktree.revision += 1, false),
        (|held| held.sandbox_fence = None, false),
        (|held| held.sandbox.runtime = None, false),
        (|held| held.sandbox.lifecycle.home = None, false),
    ];
    for (index, (change, applied)) in changes.into_iter().enumerate() {
        let mut parents = start.parents();
        change(&mut parents);
        let server = Server::holds(&start.row);
        let seen = publish(&start, server, parents, 9, |_| {}).await;
        let answer = if applied {
            Confirmed::Applied(())
        } else {
            Confirmed::Superseded
        };
        assert_eq!(seen.answer, Ok(answer), "case {index}");
        assert_eq!(seen.effects.contains(&"fence"), applied);
    }
    for held in [(false, true), (true, false)] {
        let server = Server::holds(&start.row);
        let refused = |store: &mut StartedStore| store.held = held;
        let seen = publish(&start, server, start.parents(), 9, refused).await;
        assert_eq!(seen.answer, Ok(Confirmed::Superseded));
        assert_eq!(seen.count("update"), 0);
    }
}

fn message() -> FirstMessageRecord {
    let key = &reserving().claim.agent.creation_key;
    FirstMessageRecord::new(key, "Inspect the workspace", AT).unwrap()
}

#[tokio::test]
async fn an_owner_may_rename_an_agent_and_write_to_it_during_its_open() {
    assert_eq!(agent_since(true, 7, 7), AgentSince::Claimed);
    assert_eq!(agent_since(true, 7, 8), AgentSince::Claimed);
    assert_eq!(agent_since(false, 7, 8), AgentSince::Later);
    assert_eq!(agent_since(false, 7, 7), AgentSince::Other);
    assert_eq!(agent_since(false, 7, 6), AgentSince::Other);
    assert_eq!(new_first_message(None, Some(&3)), Some(&3));
    assert_eq!(new_first_message(Some(&3), Some(&4)), None);
    assert_eq!(new_first_message::<u8>(Some(&3), None), None);
    assert_eq!(new_first_message::<u8>(None, None), None);

    let start = opening();
    let changes: [(&str, fn(&mut Agent), bool); 7] = [
        (
            "a title",
            |agent| {
                agent.title = Some("renamed".into());
                agent.conversation.last_seq += 1;
            },
            true,
        ),
        (
            "a title without its row",
            |agent| agent.title = Some("renamed".into()),
            false,
        ),
        (
            "a message",
            |agent| {
                agent.conversation.first_message = Some(message());
                agent.conversation.last_seq += 1;
            },
            true,
        ),
        (
            "a title and a message",
            |agent| {
                agent.title = Some("renamed".into());
                agent.conversation.first_message = Some(message());
                agent.conversation.last_seq += 2;
            },
            true,
        ),
        (
            "another log row",
            |agent| agent.conversation.last_seq += 1,
            false,
        ),
        ("another attempt", |agent| agent.work.attempts += 1, false),
        (
            "the claimed revision",
            |agent| {
                agent.revision -= 1;
                agent.title = Some("renamed".into());
                agent.conversation.last_seq += 1;
            },
            false,
        ),
    ];
    for (what, change, applied) in changes {
        let server = Server::holds(&changed(&start, change));
        let bound = |store: &mut StartedStore| {
            store.binding = Some(trigger_binding(AT));
            store.pending = true;
        };
        let seen = publish(&start, server, start.parents(), 9, bound).await;
        let answer = if applied {
            Confirmed::Applied(())
        } else {
            Confirmed::Superseded
        };
        assert_eq!(seen.answer, Ok(answer), "{what} {:?}", seen.commands);
        assert_eq!(seen.effects.contains(&"parents"), applied, "{what}");
    }
}

#[tokio::test]
async fn a_new_first_message_must_still_wait() {
    let message = NewMessage {
        claimed_command: false,
        claimed_hold: false,
        bound: true,
        pending: true,
        queued: true,
        attempt: 0,
        recovery: 0,
    };
    assert!(new_message_waits(message));
    for refused in [
        NewMessage {
            claimed_command: true,
            ..message
        },
        NewMessage {
            claimed_hold: true,
            ..message
        },
        NewMessage {
            bound: false,
            ..message
        },
        NewMessage {
            pending: false,
            ..message
        },
        NewMessage {
            queued: false,
            ..message
        },
        NewMessage {
            attempt: 1,
            ..message
        },
        NewMessage {
            recovery: 1,
            ..message
        },
    ] {
        assert!(!new_message_waits(refused), "{refused:?}");
    }

    let start = opening();
    let row = |change: fn(&mut FirstMessageRecord)| {
        let mut first = self::message();
        change(&mut first);
        changed(&start, |agent| {
            agent.conversation.first_message = Some(first);
            agent.conversation.last_seq += 1;
        })
    };
    let untouched = row(|_| {});
    let mut claimed = opening();
    claimed.claim.first_command = Some(command().receipt);
    for (start, row, bound, pending) in [
        (&start, &untouched, false, true),
        (&start, &untouched, true, false),
        (&claimed, &untouched, true, true),
        (
            &start,
            &row(|first| first.state = FirstMessageDelivery::DispatchFenced),
            true,
            true,
        ),
        (&start, &row(|first| first.attempt = 1), true, true),
        (
            &start,
            &row(|first| first.recovery_generation = 1),
            true,
            true,
        ),
    ] {
        let prepare = |store: &mut StartedStore| {
            store.binding = bound.then(|| trigger_binding(AT));
            store.pending = pending;
        };
        let seen = publish(start, Server::holds(row), start.parents(), 9, prepare).await;
        assert_ne!(seen.answer, Ok(Confirmed::Applied(())));
        assert_eq!(seen.count("update"), 0);
    }
}

#[tokio::test]
async fn a_notice_adds_its_own_row_to_the_position() {
    assert_eq!(position_with_notice(4, None), Ok(4));
    assert_eq!(position_with_notice(4, Some(Some(5))), Ok(5));
    for head in [None, Some(3), Some(4), Some(6)] {
        assert_eq!(position_with_notice(4, Some(head)), Ok(4));
    }
    let largest = i64::MAX as u64;
    let too_large = NumbersRefusal::TooLarge(NoticeNumber::Position(largest + 1));
    assert_eq!(position_with_notice(largest, Some(None)), Err(too_large));
    let last = NumbersRefusal::LastPosition;
    assert_eq!(position_with_notice(u64::MAX, Some(None)), Err(last));
    assert_eq!(position_with_notice(u64::MAX, None), Ok(u64::MAX));

    // A notice is confirmed behind an earlier title, but not in front of a later one.
    let start = opening();
    let (noticed, _) = noticed(&start);
    let revision = start.claim.agent.revision as i64;
    for (head, prior, answer) in [
        (3_i64, revision + 1, Confirmed::Replayed(())),
        (2, revision, Confirmed::Superseded),
    ] {
        let mut row = changed(&start, |agent| {
            agent.title = Some("renamed".into());
            agent.revision += 1;
            agent.conversation.last_seq += 2;
        });
        let mut notice = noticed.get_document(NOTICE).unwrap().clone();
        notice.extend(doc! {"prior_revision": prior, "revision": prior + 1, "log_head": head});
        row.insert(NOTICE, notice);
        let server = Server {
            log: Some(recorded(&start, head as u64)),
            ..Server::holds(&row)
        };
        let parents = waiting(&start, SandboxSignInState::Required);
        let seen = publish(&start, server, parents, 9, |_| {}).await;
        assert_eq!(seen.answer, Ok(answer), "{head}");
    }
}

#[tokio::test]
async fn a_repeated_notice_is_committed_too() {
    let end = |written| notice_end(written, |error: &u8| *error == 3);
    for confirmed in [Confirmed::Applied(()), Confirmed::Replayed(())] {
        assert_eq!(end(Ok(confirmed)), NoticeEnd::Commit(confirmed));
    }
    for refused in [Confirmed::StaleFence, Confirmed::Superseded] {
        assert_eq!(end(Ok(refused)), NoticeEnd::Abort(Ok(refused)));
    }
    assert_eq!(end(Err(3)), NoticeEnd::Again);
    assert_eq!(end(Err(4)), NoticeEnd::Abort(Err(4)));

    let start = opening();
    let (row, log) = noticed(&start);
    let server = Server {
        log: Some(log),
        ..Server::holds(&row)
    };
    let parents = waiting(&start, SandboxSignInState::Required);
    let seen = publish(&start, server, parents, 9, |_| {}).await;
    assert_eq!(seen.last().unwrap(), "commitTransaction");

    // A transient error starts again at most five times, also after an abort that failed.
    for abort in [accepted(), failure(8000, false)] {
        let server = Server {
            update: failure(112, true),
            abort,
            ..Server::holds(&start.row)
        };
        let seen = publish(&start, server, start.parents(), 99, |_| {}).await;
        assert_eq!(seen.answer, Err(SandboxStoreError::Conflict));
        assert_eq!(seen.count("update"), 5);
    }
    let server = Server {
        update: failure(8000, false),
        ..Server::holds(&start.row)
    };
    let seen = publish(&start, server, start.parents(), 99, |_| {}).await;
    assert!(matches!(
        seen.answer,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(seen.count("update"), 1);
}

#[tokio::test]
async fn a_notice_counts_only_for_a_current_operation() {
    let (applied, yes) = (Confirmed::Applied(()), || true);
    assert_eq!(notice_answer(true, applied).settle(yes), Some(applied));
    let answer = notice_answer(true, applied).settle(|| false);
    assert_eq!(answer, Some(Confirmed::Superseded));
    let unasked = || -> bool { panic!("an aborted commit has no answer") };
    assert_eq!(notice_answer(false, applied).settle(unasked), None);

    // The operation is asked before the first read, with the parents, and after the commit.
    let start = opening();
    for (current, answer, last) in [
        (0, Confirmed::Superseded, None),
        (1, Confirmed::Superseded, Some("abortTransaction")),
        (2, Confirmed::Superseded, Some("commitTransaction")),
        (3, Confirmed::Applied(()), Some("commitTransaction")),
    ] {
        let server = Server::holds(&start.row);
        let seen = publish(&start, server, start.parents(), current, |_| {}).await;
        assert_eq!(seen.answer, Ok(answer), "{current}");
        assert_eq!(seen.last().as_deref(), last, "{current}");
    }
    let mut ending = opening();
    ending.claim.lease.phase = OpExecPhase::FencingRollback;
    ending.context.lease.phase = OpExecPhase::FencingRollback;
    let (server, looks) = (Server::holds(&ending.row), Looks::current(usize::MAX));
    let seen = publish_under(&looks, &ending, server, ending.parents(), |_| {}).await;
    assert_eq!(seen.answer, Ok(Confirmed::Superseded));
    assert_eq!(looks.count(), 0);

    // Once before the first read and once with the parents. Only a committed notice asks again.
    let mut aborted = Server::holds(&start.row);
    aborted.commit = failure(251, true);
    let mut failing = Server::holds(&start.row);
    failing.update = failure(8000, false);
    for (server, asked) in [
        (Server::holds(&start.row), 3),
        (aborted, 5 * 2),
        (failing, 2),
    ] {
        let looks = Looks::current(usize::MAX);
        publish_under(&looks, &start, server, start.parents(), |_| {}).await;
        assert_eq!(looks.count(), asked);
    }

    // An aborted commit starts again. Any other failure of it is reported.
    for (commit, commits) in [(failure(251, true), 5), (failure(8000, false), 1)] {
        let server = Server {
            commit,
            ..Server::holds(&start.row)
        };
        let seen = publish(&start, server, start.parents(), 99, |_| {}).await;
        assert_eq!(seen.count("commitTransaction"), commits);
        let conflict = seen.answer == Err(SandboxStoreError::Conflict);
        assert!(seen.answer.is_err() && conflict == (commits == 5));
    }
}

#[tokio::test]
async fn a_ready_agent_completes_the_sign_in_of_its_sandbox() {
    let start = opening();
    let mut next = start.claim.agent.clone();
    next.status = AgentStatus::Ready;
    for (state, written) in [
        (SandboxSignInState::Required, 1),
        (SandboxSignInState::Complete, 0),
    ] {
        let (store, commands) = Server::holds(&start.row).start().await;
        let mut session = store.base.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let sandbox = waiting(&start, state).sandbox;
        let (current, lease) = (&start.claim.agent, &start.claim.lease);
        let rows = sign_in_rows(&store);
        record_sign_in_complete(&rows, &mut scope, &sandbox, current, &next, lease)
            .await
            .unwrap();
        let updates = updates(&commands, "sandboxes");
        assert_eq!(updates.len(), written);
        for update in &updates {
            let record = set(update).get_document("record").unwrap().clone();
            let credential = record.get_document("credential").unwrap();
            let complete = serialize_to_bson(&SandboxSignInState::Complete).unwrap();
            assert_eq!(credential.get("sign_in"), Some(&complete));
        }
    }
}
