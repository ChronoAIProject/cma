use std::sync::{Arc, Mutex};

use cma_core_store::confirmed_write::{
    confirmed_write,
    rules::{
        attempted_round, lost_commit_readback, unsent_write_step, Readback, RoundStep, UnsentEnd,
        UnsentStep, UnsentWrite,
    },
    Attempted, LostCommit, WriteReports,
};
use cma_core_store::sandbox_transactions::{
    retirement_attempts::RetirementAttemptError, ApplyError,
};
use cma_core_store::transaction_terminal::publication::{commit_transaction, start_transaction};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document, Timestamp},
    Client, ClientSession,
};

use super::scripted_server::{accepted, failure, found, matched, names, server, Commands};

const REPORTS: WriteReports = WriteReports {
    wait: "fixture commit",
    untimed: |_| "no operation time".into(),
    late: |reason, _| format!("late: {reason}"),
    exhausted: |last| format!("exhausted: {last}"),
};
const TIME: Timestamp = Timestamp {
    time: 7,
    increment: 1,
};

fn unavailable<T>(text: &str) -> Result<T, SandboxStoreError> {
    Err(SandboxStoreError::Unavailable(text.into()))
}

/// The text of the driver for the failure that the test server sends.
fn driver_text(result: Result<u8, SandboxStoreError>) -> String {
    match result {
        Err(SandboxStoreError::Unavailable(text)) => text,
        other => panic!("expected an unavailable store, got {other:?}"),
    }
}

/// A commit whose reply was lost, or one that the server refused.
fn commit_failure(label: Option<&str>) -> Document {
    let labels: Vec<_> = label.into_iter().collect();
    doc! {"ok": 0, "code": 8, "codeName": "Fixture", "errmsg": "fixture", "errorLabels": labels}
}

/// One write of a fixture row in its own transaction.
async fn write(client: &Client, session: &mut ClientSession) -> Result<(), RetirementAttemptError> {
    start_transaction(session)
        .await
        .map_err(RetirementAttemptError::Start)?;
    client
        .database("fixture")
        .collection::<Document>("rows")
        .update_one(doc! {"_id": "row"}, doc! {"$set": {"n": 1}})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(())
}

/// What the read of a stored result was asked for: the record, the time and the commit error.
type Reads = Arc<Mutex<Vec<(&'static str, Timestamp, String)>>>;

async fn run(client: &Client, reads: &Reads) -> Result<u8, SandboxStoreError> {
    confirmed_write(
        client,
        REPORTS,
        client,
        |session, client| {
            Box::pin(async move {
                write(client, session).await?;
                Ok(Attempted::Written {
                    answer: 1_u8,
                    record: "record",
                })
            })
        },
        commit_transaction,
        |answer, record, lost: LostCommit| {
            reads.lock().unwrap().push((record, lost.time, lost.error));
            async move { Ok(answer + 1) }
        },
    )
    .await
}

/// A server that answers the reads of the start and every write, and commits as the test says.
async fn committing(
    update: impl Fn() -> Document + Send + Sync + 'static,
    commit: impl Fn() -> Document + Send + Sync + 'static,
) -> (Client, Commands) {
    server(move |name, _| match name {
        "update" => update(),
        "commitTransaction" => commit(),
        "find" | "aggregate" => found([]),
        _ => accepted(),
    })
    .await
}

fn timed(mut answer: Document) -> Document {
    answer.insert("operationTime", TIME);
    answer
}

/// The application calls the loop in boxed futures that move between threads. This does not compile
/// when the loop loses that proof, for example through a generic async closure.
#[test]
fn a_write_can_move_between_threads() {
    type Encoder = dyn Fn(&str) -> u8 + Send + Sync;
    fn written<'a>(
        client: &'a Client,
        id: &'a str,
        encode: Arc<Encoder>,
    ) -> BoxFuture<'a, Result<u8, SandboxStoreError>> {
        Box::pin(async move {
            confirmed_write(
                client,
                REPORTS,
                &(client, id, encode.as_ref()),
                |session, (client, id, encode)| {
                    Box::pin(async move {
                        write(client, session).await?;
                        let answer = encode(id);
                        Ok(Attempted::Written { answer, record: () })
                    })
                },
                commit_transaction,
                |answer, (), _| {
                    let client = client.clone();
                    async move {
                        drop(client);
                        Ok(answer)
                    }
                },
            )
            .await
        })
    }
    let _ = written;
}

#[test]
fn only_a_written_answer_is_committed() {
    type Step = RoundStep<u8, &'static str, &'static str>;
    let written = Attempted::Written {
        answer: 2,
        record: "row",
    };
    let commit = Step::Commit {
        answer: 2,
        record: "row",
    };
    assert_eq!(attempted_round(Ok(Attempted::Kept(1))), Step::Keep(1));
    assert_eq!(attempted_round(Ok(written)), commit);
    assert_eq!(attempted_round(Err("lost")), Step::Unsent("lost"));
}

#[test]
fn a_lost_commit_is_read_at_its_own_time() {
    let timed = Readback::At {
        time: TIME,
        error: "lost",
    };
    assert_eq!(lost_commit_readback(Some(TIME), "lost"), timed);
    let untimed = lost_commit_readback::<Timestamp, _>(None, "lost");
    assert_eq!(untimed, Readback::Untimed("lost"));
}

#[test]
fn only_a_transient_failure_is_repeated() {
    let step = |abort, end| UnsentStep { abort, end };
    for (transient, end) in [
        (true, UnsentEnd::Again("error")),
        (false, UnsentEnd::Unavailable("error")),
    ] {
        let error = "error";
        let failed: UnsentStep<(), _> = unsent_write_step(UnsentWrite::Driver { transient, error });
        assert_eq!(failed, step(true, end));
        let unstarted = unsent_write_step(UnsentWrite::<(), _>::NotStarted { transient, error });
        assert_eq!((unstarted.abort, unstarted.end), (false, failed.end));
    }
    let refused = unsent_write_step(UnsentWrite::<_, ()>::Refused("refusal"));
    assert_eq!(
        (refused.abort, refused.end),
        (true, UnsentEnd::Refused("refusal"))
    );
}

#[tokio::test]
async fn a_confirmed_commit_gives_its_answer_without_a_read() {
    let (client, commands) = committing(|| matched(1), accepted).await;
    let reads = Reads::default();
    assert_eq!(run(&client, &reads).await, Ok(1));
    assert_eq!(names(&commands), ["update", "commitTransaction"]);
    assert!(reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_kept_answer_is_never_committed() {
    let (client, commands) = committing(|| matched(1), accepted).await;
    let answer = confirmed_write(
        &client,
        REPORTS,
        &client,
        |session, client| {
            Box::pin(async move {
                write(client, session).await?;
                Ok(Attempted::<_, ()>::Kept(3_u8))
            })
        },
        commit_transaction,
        |_, (), _| async { panic!("a kept answer has nothing to confirm") },
    )
    .await;
    assert_eq!(answer, Ok(3));
    assert_eq!(names(&commands), ["update", "abortTransaction"]);
}

#[tokio::test]
async fn a_lost_attempt_is_aborted_and_repeated() {
    let (client, commands) = committing(|| failure(112, true), accepted).await;
    let text = driver_text(run(&client, &Reads::default()).await);
    assert!(
        text.starts_with("exhausted: ") && text.contains("fixture"),
        "{text}"
    );
    assert_eq!(names(&commands), ["update", "abortTransaction"].repeat(5));
    // A commit that was lost to another writer stored nothing, so the write is made again.
    let lost = || commit_failure(Some("TransientTransactionError"));
    let (client, commands) = committing(|| matched(1), lost).await;
    let reads = Reads::default();
    let text = driver_text(run(&client, &reads).await);
    assert!(
        text.starts_with("exhausted: ") && text.contains("fixture"),
        "{text}"
    );
    let observed = names(&commands);
    assert_eq!(observed.iter().filter(|name| *name == "update").count(), 5);
    assert!(reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_refusal_or_another_failure_ends_the_write() {
    let (client, commands) = committing(|| failure(11, false), accepted).await;
    let text = driver_text(run(&client, &Reads::default()).await);
    assert!(
        !text.starts_with("exhausted") && text.contains("fixture"),
        "{text}"
    );
    assert_eq!(names(&commands), ["update", "abortTransaction"]);
    let (client, commands) = committing(|| matched(1), accepted).await;
    let refused: Result<u8, _> = confirmed_write(
        &client,
        REPORTS,
        &client,
        |session, client| {
            Box::pin(async move {
                write(client, session).await?;
                Err::<Attempted<u8, ()>, _>(ApplyError::Domain(SandboxStoreError::Conflict).into())
            })
        },
        commit_transaction,
        |_, (), _| async { panic!("a refused write has nothing to confirm") },
    )
    .await;
    assert_eq!(refused, Err(SandboxStoreError::Conflict));
    assert_eq!(names(&commands), ["update", "abortTransaction"]);
}

#[tokio::test]
async fn a_failed_commit_keeps_its_error() {
    let (client, commands) = committing(|| matched(1), || commit_failure(None)).await;
    let reads = Reads::default();
    let text = driver_text(run(&client, &reads).await);
    assert!(
        !text.starts_with("exhausted") && text.contains("fixture"),
        "{text}"
    );
    assert_eq!(
        names(&commands)
            .iter()
            .filter(|name| *name == "update")
            .count(),
        1
    );
    assert!(reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_commit_without_a_reply_is_settled_by_its_stored_result() {
    let lost = || commit_failure(Some("UnknownTransactionCommitResult"));
    let (client, commands) = committing(|| timed(matched(1)), lost).await;
    let reads = Reads::default();
    assert_eq!(run(&client, &reads).await, Ok(2));
    let reads = reads.lock().unwrap();
    let [(record, time, error)] = reads.as_slice() else {
        panic!("expected one read, got {reads:?}");
    };
    assert_eq!((*record, *time), ("record", TIME));
    assert!(error.contains("fixture"), "{error}");
    let observed = names(&commands);
    assert_eq!(observed.iter().filter(|name| *name == "update").count(), 1);
    assert!(!observed.contains(&"abortTransaction".to_owned()));
}

#[tokio::test]
async fn a_commit_without_a_reply_and_without_a_time_reads_nothing() {
    let lost = || commit_failure(Some("UnknownTransactionCommitResult"));
    let (client, _) = committing(|| matched(1), lost).await;
    let reads = Reads::default();
    assert_eq!(run(&client, &reads).await, unavailable("no operation time"));
    assert!(reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_read_that_ends_without_a_result_names_the_commit() {
    let lost = || commit_failure(Some("UnknownTransactionCommitResult"));
    let (client, _) = committing(|| timed(matched(1)), lost).await;
    let result: Result<u8, _> = confirmed_write(
        &client,
        REPORTS,
        &client,
        |session, client| {
            Box::pin(async move {
                write(client, session).await?;
                Ok(Attempted::Written {
                    answer: 1_u8,
                    record: (),
                })
            })
        },
        commit_transaction,
        |_, (), _| async { panic!("the read stops") },
    )
    .await;
    assert_eq!(
        result,
        unavailable("late: fixture commit task terminated before completion")
    );
}
