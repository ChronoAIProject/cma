use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        conversation::{ConversationReceipt, WriterOwnership},
        TransactionLogError,
    },
    checkpoint_replay_authority::readback::{require_checkpoint_writer, CheckpointReadBack},
    CoreStore,
};
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        store::{AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::bson::{doc, Document, Timestamp};

use super::{
    agent_log_conversation::{
        answer, checkpoint, conversing, done, holding, in_segments, row, UPDATE,
    },
    agent_log_legacy_proof::LentStore,
    played_server::{self, aborted, page, refused, sent, take, Server},
};

const HEAD: u64 = 4;
const OTHER_UPDATE: &str = "93111111-1111-4111-8111-111111111113";
const TIME: Timestamp = Timestamp {
    time: 17,
    increment: 3,
};
type Answer = Result<Option<AgentUpdateOutcome>, SandboxStoreError>;

fn asked<'a>(agent: &'a AgentId, next: &'a AgentMessageCheckpoint) -> CheckpointReadBack<'a> {
    CheckpointReadBack {
        agent,
        expected: None,
        next,
        repair_anchor: false,
        capacity: None,
        publication: None,
    }
}

async fn read_back(
    (store, server): &(LentStore, Server),
    rows: Vec<Document>,
    asked: &CheckpointReadBack<'_>,
) -> Answer {
    server.lock().unwrap().find("agents", page(rows));
    let core = CoreStore::new(store.client.database(played_server::DATABASE));
    let answer = core
        .read_back_checkpoint(store.logs(), asked, TIME, |error| {
            SandboxStoreError::Corrupt(format!("command: {error}"))
        })
        .await;
    server.lock().unwrap().finds.clear();
    answer
}

/// The collections that were read. Every read belongs to the snapshot of the commit.
fn read(server: &Server) -> Vec<String> {
    let commands = take(server);
    let read = commands.iter().map(|command| {
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "snapshot");
        assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), TIME);
        command.get_str("find").unwrap().to_owned()
    });
    read.collect()
}

#[tokio::test]
async fn a_stored_checkpoint_is_found_at_the_time_of_its_commit() {
    let played = LentStore::played(false).await;
    let server = &played.1;
    let agent = conversing(HEAD);
    let next = checkpoint(&agent, UPDATE);
    let asked = asked(&agent.id, &next);
    let stored = holding(row(HEAD), &next);
    let found = Ok(Some(next.outcome.clone()));

    assert_eq!(
        read_back(&played, vec![stored.clone()], &asked).await,
        found
    );
    assert_eq!(read(server), ["agents"]);
    let segmented = in_segments(stored.clone());
    assert_eq!(read_back(&played, vec![segmented], &asked).await, found);

    // Without the Agent, without a checkpoint and after another update there is no answer.
    let other = holding(row(HEAD), &checkpoint(&agent, OTHER_UPDATE));
    for rows in [vec![], vec![row(HEAD)], vec![other]] {
        assert_eq!(read_back(&played, rows, &asked).await, Ok(None));
    }

    // Another content under the same update is a conflict. In segments it is no answer.
    let mut changed = next.clone();
    changed.native_conversation_id.push('x');
    let changed = holding(row(HEAD), &changed);
    assert_eq!(
        read_back(&played, vec![changed.clone()], &asked).await,
        Err(SandboxStoreError::Conflict)
    );
    let changed = in_segments(changed);
    assert_eq!(read_back(&played, vec![changed], &asked).await, Ok(None));
    read(server);

    server.lock().unwrap().find("agents", refused());
    let lost = read_back(&played, vec![], &asked).await;
    assert!(matches!(lost, Err(SandboxStoreError::Unavailable(_))));
}

#[tokio::test]
async fn a_found_checkpoint_still_needs_its_agent_and_its_position() {
    let played = LentStore::played(false).await;
    let agent = conversing(HEAD);
    let next = checkpoint(&agent, UPDATE);
    let stored = holding(row(HEAD), &next);
    let mut asked = asked(&agent.id, &next);
    asked.expected = Some(&agent);
    let found = Ok(Some(next.outcome.clone()));
    assert_eq!(
        read_back(&played, vec![stored.clone()], &asked).await,
        found
    );

    // The Agent went on after the commit.
    let mut later = stored.clone();
    later.insert("last", HEAD as i64 + 1);
    assert_eq!(
        read_back(&played, vec![later.clone()], &asked).await,
        Err(SandboxStoreError::Conflict)
    );
    // An update that is not stored is not compared with the Agent.
    let other = checkpoint(&agent, OTHER_UPDATE);
    asked.next = &other;
    assert_eq!(read_back(&played, vec![later], &asked).await, Ok(None));

    // A repair waits until the stored checkpoint stands where it was moved to.
    let mut moved = next.clone();
    moved.after_seq += 1;
    asked.expected = None;
    asked.next = &moved;
    for (repair, answer) in [(false, found), (true, Ok(None))] {
        asked.repair_anchor = repair;
        assert_eq!(
            read_back(&played, vec![stored.clone()], &asked).await,
            answer
        );
    }
}

#[tokio::test]
async fn published_rows_belong_to_the_answer() {
    let played = LentStore::played(false).await;
    let server = &played.1;
    let agent = conversing(HEAD);
    let next = checkpoint(&agent, UPDATE);
    let stored = holding(row(HEAD), &next);
    let entry = |seq: u64| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::ModeChanged {
            mode: format!("mode-{seq}"),
        },
    };
    let receipt = ConversationReceipt {
        segmented: None,
        command_dispatch: None,
        agent: agent.clone(),
        logs: vec![entry(HEAD)],
    };
    let mut asked = asked(&agent.id, &next);
    asked.publication = Some(&receipt);
    let log = |last: u64| {
        let rows = (1..=last).map(|seq| log_document(&entry(seq)).unwrap());
        page(rows.collect())
    };
    let publish = |agents: usize, head: u64| {
        let mut server = server.lock().unwrap();
        for _ in 0..agents {
            server.find("agents", page(vec![holding(row(head), &next)]));
        }
        server.find("agent_log", log(head));
    };

    server
        .lock()
        .unwrap()
        .find("agents", page(vec![stored.clone()]));
    publish(2, HEAD);
    let found = read_back(&played, vec![], &asked).await;
    assert_eq!(found, Ok(Some(next.outcome.clone())));
    assert_eq!(read(server), ["agents", "agents", "agents", "agent_log"]);

    // The checkpoint alone is no proof: its rows are missing, or the Agent is another one.
    server.lock().unwrap().find("agents", page(vec![stored]));
    publish(2, HEAD + 1);
    assert_eq!(read_back(&played, vec![], &asked).await, Ok(None));
    assert_eq!(read(server), ["agents", "agents"]);

    // Without the exact checkpoint no row is read.
    let other = holding(row(HEAD), &checkpoint(&agent, OTHER_UPDATE));
    assert_eq!(read_back(&played, vec![other], &asked).await, Ok(None));
    assert_eq!(read(server), ["agents"]);
}

fn token(agent: &Agent, member: &str) -> OwnershipToken {
    OwnershipToken {
        agent_id: agent.id.clone(),
        instance_id: member.into(),
        epoch: 1,
        protocol: 1,
    }
}

#[tokio::test]
async fn a_writer_is_proved_without_a_commit() {
    let (store, server) = LentStore::played(false).await;
    let agent = conversing(HEAD);
    let next = checkpoint(&agent, UPDATE);
    let stored = holding(row(HEAD), &next);
    let owner = token(&agent, "member");
    let mut foreign = owner.clone();
    foreign.agent_id = AgentId("another".into());
    let ownership = |owned| WriterOwnership {
        owned,
        fence: |store: &LentStore, _, _| done(store, "owner"),
    };
    let mut asked = asked(&agent.id, &next);
    asked.expected = Some(&agent);
    let authority = asked.authority();
    let changed = holding(row(HEAD), &checkpoint(&agent, OTHER_UPDATE));
    let cases = [
        (Some(&owner), page(vec![stored.clone()]), "stored", 1, true),
        (Some(&owner), page(vec![]), "absent", 1, true),
        (Some(&owner), page(vec![row(HEAD)]), "conflict", 1, true),
        (
            Some(&owner),
            page(vec![holding(row(HEAD + 1), &next)]),
            "conflict",
            1,
            true,
        ),
        (Some(&owner), page(vec![changed]), "conflict", 1, true),
        (Some(&owner), aborted(), "driver", 1, true),
        (Some(&owner), refused(), "driver", 1, true),
        // The fence comes first. Without the own token nothing is read.
        (
            Some(&foreign),
            page(vec![stored.clone()]),
            "conflict",
            0,
            false,
        ),
        (None, page(vec![stored.clone()]), "conflict", 0, false),
    ];
    for (place, (owner, rows, expected, fences, reads)) in cases.into_iter().enumerate() {
        let mut session = store.session().await;
        server.lock().unwrap().find("agents", rows);
        let proved = require_checkpoint_writer(
            store.logs(),
            &ownership(true),
            (&agent.id, owner),
            authority,
            &next,
            &mut session,
        )
        .await;
        assert_eq!(answer(proved), expected, "case {place}");
        assert_eq!(store.effects().len(), fences, "case {place}");
        let sent = sent(&server);
        assert_eq!(sent.contains(&"find agents".into()), reads, "case {place}");
        assert!(!sent.contains(&"commitTransaction".into()), "case {place}");
        if expected != "driver" {
            assert!(sent.contains(&"abortTransaction".into()), "case {place}");
        }
        server.lock().unwrap().finds.clear();
    }

    // Without an expected Agent the fence alone decides, and no row is read.
    let mut session = store.session().await;
    let proved = require_checkpoint_writer(
        store.logs(),
        &ownership(false),
        (&agent.id, None),
        None,
        &next,
        &mut session,
    )
    .await;
    assert!(matches!(proved, Ok::<(), TransactionLogError>(())));
    let sent = sent(&server);
    assert!(!sent.contains(&"find agents".into()) && !sent.contains(&"commitTransaction".into()));
}
