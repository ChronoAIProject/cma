//! A command that ends before its dispatch closes its first message.
use super::{
    admission_records::Rows,
    agent_first_command::finds,
    agent_reuse_history::{log, statement, LAST},
    history_log::{damage, quarantined, HistoryLog},
    mongo_peer::Peer,
    trigger_first_messages::{changed, without, Bound, Store, StoredRows},
};
use cma_core_store::{
    agent_log_segments::{log_store::log_database, TransactionLogError},
    agent_log_storage::{parse_integrity, scan_telemetry::ScanCaller, INTEGRITY_FIELD},
    sandbox_storage::agent_records::agent_document,
    trigger_first_messages::{
        projection::{close_undispatched, is_queued, ClosingWork},
        COLLECTION,
    },
};
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandFailureCode},
    store::SandboxStoreError,
    Agent, AgentLogEntry, FirstMessageDelivery,
};
use mongodb::bson::{deserialize_from_bson, doc, Document};

const ENDED: &str = "2026-09-05T00:10:00Z";

#[test]
fn only_a_queued_message_is_closed() {
    assert!(is_queued(FirstMessageDelivery::Queued));
    for state in [
        FirstMessageDelivery::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved,
        FirstMessageDelivery::Completed,
        FirstMessageDelivery::Failed,
        FirstMessageDelivery::RecoveryRequired,
    ] {
        assert!(!is_queued(state));
    }
}

/// A bound message whose Agent has a log of eleven entries, and its refused command.
fn ended(mut bound: Bound) -> Bound {
    bound.agent.conversation.last_seq = LAST;
    let revision = bound.command.revision;
    let code = CommandFailureCode::QueueTimeout;
    let ended = bound.command.reject_unclaimed(revision, code, ENDED.into());
    ended.unwrap();
    bound
}

struct Closed {
    answer: Result<(), &'static str>,
    sent: Vec<Document>,
    scans: Vec<(ScanCaller, String, u64, &'static str)>,
}

/// Close the message of this command on these rows. The writer's fence is a read of `fence`.
async fn close(agent: &Agent, command: &AdmittedAgentCommand, rows: StoredRows, n: i32) -> Closed {
    close_over(Ok(log(agent, None)), agent, command, rows, n).await
}

async fn close_over(
    log: Result<Vec<AgentLogEntry>, TransactionLogError>,
    agent: &Agent,
    command: &AdmittedAgentCommand,
    rows: StoredRows,
    n: i32,
) -> Closed {
    let rows = Rows(rows);
    let peer = Peer::start(move |command| {
        if command.contains_key("update") {
            Some(doc! {"ok": 1, "n": n, "nModified": n})
        } else {
            rows.answer(command)
        }
    })
    .await;
    let store = HistoryLog::new(&peer, log);
    let binding = Store::new(&peer);
    let work = ClosingWork {
        store: store.logs(),
        binding: binding.rows(),
        fence_agent: |store: &HistoryLog, id, session| {
            Box::pin(async move {
                let fences = log_database(store.logs()).collection::<Document>("fence");
                let held = fences.find_one(doc! {"_id": id.as_str()}).session(session);
                match held.await.map_err(TransactionLogError::Driver)? {
                    Some(_) => Err(SandboxStoreError::Conflict.into()),
                    None => Ok(()),
                }
            })
        },
    };
    let mut session = peer.client.start_session().await.unwrap();
    let answer = close_undispatched(work, command, &mut session).await;
    let answer = answer.map_err(|error| match error {
        TransactionLogError::Domain(SandboxStoreError::Conflict) => "conflict",
        TransactionLogError::Domain(SandboxStoreError::Corrupt(_)) => "corrupt",
        TransactionLogError::Domain(error) => panic!("{error}"),
        TransactionLogError::Driver(error) => panic!("{error}"),
    });
    Closed {
        answer,
        sent: peer.sent(),
        scans: store.scans(),
    }
}

#[tokio::test]
async fn a_command_that_never_ran_closes_its_message() {
    for bound in Bound::every().map(ended) {
        let closed = close(&bound.agent, &bound.command, bound.rows(), 1).await;
        assert_eq!(closed.answer, Ok(()));
        let scan = (
            ScanCaller::ConversationPublication,
            "agt_fixture".to_owned(),
            LAST,
            "transaction",
        );
        assert_eq!(closed.scans, [scan]);
        assert_eq!(finds(&closed.sent)[..3], ["agents", COLLECTION, "fence"]);
        let [.., update, insert] = &closed.sent[..] else {
            panic!("two writes");
        };
        assert_eq!(update.get_str("update").unwrap(), "agents");
        let (filter, update) = statement(update);
        let revision = bound.agent.revision as i64;
        let read = doc! {"_id": "agt_fixture", "revision": revision, "last_seq": LAST as i64};
        assert_eq!(filter, read);
        let set = update.get_document("$set").unwrap();
        assert_eq!(set.get_i64("revision").unwrap(), revision + 1);
        assert_eq!(set.get_i64("last_seq").unwrap(), LAST as i64 + 1);
        let proof = parse_integrity(set).unwrap().unwrap();
        assert!(set.contains_key(INTEGRITY_FIELD));
        assert_eq!(
            (proof.head_seq, proof.bound_agent_revision),
            (LAST + 1, bound.agent.revision + 1)
        );
        let record = set.get("record").unwrap().clone();
        let agent: Agent = deserialize_from_bson(record).unwrap();
        assert_eq!(agent.updated_at, ENDED);
        let message = agent.conversation.first_message.unwrap();
        assert_eq!(message.state, FirstMessageDelivery::Failed);
        assert_eq!(message.failed_at.as_deref(), Some(ENDED));

        assert_eq!(insert.get_str("insert").unwrap(), "agent_log");
        let rows = insert.get_array("documents").unwrap();
        let [row] = &rows[..] else {
            panic!("one entry");
        };
        let row = row.as_document().unwrap();
        assert_eq!(row.get_i64("seq").unwrap(), LAST as i64 + 1);

        // Another change of the Agent keeps the entry out of the log.
        let moved = close(&bound.agent, &bound.command, bound.rows(), 0).await;
        assert_eq!(moved.answer, Err("conflict"));
        assert!(moved.sent.last().unwrap().contains_key("update"));
    }
}

#[tokio::test]
async fn damage_in_the_log_is_written_to_its_agent() {
    let bound = ended(Bound::onboarding());
    let (agent, command) = (&bound.agent, &bound.command);
    let closed = close_over(Err(damage()), agent, command, bound.rows(), 1).await;
    assert_eq!((closed.answer, closed.scans.len()), (Err("corrupt"), 1));
    assert!(quarantined(&closed.sent));
    assert!(!closed.sent.iter().any(|sent| sent.contains_key("insert")));
}

#[tokio::test]
async fn only_the_ended_command_of_the_message_closes_it() {
    let bound = ended(Bound::onboarding());
    let queued = Bound::onboarding().command;
    let mut later = super::command_row_authority::command();
    let revision = later.revision;
    let code = CommandFailureCode::QueueTimeout;
    let late = "2026-01-01T00:03:00Z";
    later.reject_unclaimed(revision, code, late.into()).unwrap();
    for command in [&queued, &later] {
        let closed = close(&bound.agent, command, bound.rows(), 1).await;
        assert_eq!((closed.answer, closed.sent.len()), (Ok(()), 0));
    }
    let gone = without(&bound.rows(), "agents");
    let closed = close(&bound.agent, &bound.command, gone, 1).await;
    assert_eq!((closed.answer, closed.sent.len()), (Ok(()), 1));
    let mut settled = bound.agent.clone();
    let message = settled.conversation.first_message.as_mut().unwrap();
    message.state = FirstMessageDelivery::Completed;
    let settled = changed(&bound.rows(), "agents", |row| {
        *row = agent_document(&settled).unwrap();
    });
    let closed = close(&bound.agent, &bound.command, settled, 1).await;
    assert_eq!(closed.answer, Ok(()));
    assert_eq!(finds(&closed.sent), ["agents", COLLECTION]);

    let mut held = bound.rows();
    held.push(("fence", doc! {"_id": "agt_fixture"}));
    let unnamed = without(&bound.rows(), COLLECTION);
    let mut other = bound.command.clone();
    other.receipt.agent_order = 2;
    for (command, rows, expected) in [
        (&bound.command, held, "conflict"),
        (&bound.command, unnamed, "corrupt"),
        (&other, bound.rows(), "corrupt"),
    ] {
        let closed = close(&bound.agent, command, rows, 1).await;
        assert_eq!(closed.answer, Err(expected));
        assert!(closed.scans.is_empty());
        assert!(!closed.sent.iter().any(|sent| sent.contains_key("update")));
    }
}
