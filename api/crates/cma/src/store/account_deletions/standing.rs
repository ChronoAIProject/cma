use super::*;
use mongodb::options::{ReadConcern, ReadPreference, SelectionCriteria};
use tokio::time::{timeout_at, Instant};

const READ_BUDGET: Duration = Duration::from_secs(2);

pub(super) async fn erasing(
    store: &MongoAccountDeletionStore,
    subject: &SubjectId,
) -> Result<bool, AccountStandingError> {
    let until = Instant::now() + READ_BUDGET;
    timeout_at(until, read(store, subject, until))
        .await
        .map_err(|_| AccountStandingError::Unavailable)?
}

fn remaining(until: Instant) -> Result<Duration, AccountStandingError> {
    // Zero maxTimeMS would disable the server-side limit.
    let budget = until.saturating_duration_since(Instant::now());
    (budget >= Duration::from_millis(1))
        .then_some(budget)
        .ok_or(AccountStandingError::Unavailable)
}

async fn read(
    store: &MongoAccountDeletionStore,
    subject: &SubjectId,
    until: Instant,
) -> Result<bool, AccountStandingError> {
    // Each invocation starts without operationTime: Mongo does not permit
    // afterClusterTime on the first, linearizable read.
    let mut session = store
        .database
        .client()
        .start_session()
        .causal_consistency(true)
        .await
        .map_err(snapshot_driver)?;
    if session.operation_time().is_some() {
        return Err(AccountStandingError::Unavailable);
    }
    // Acceptance updates this unique subject fence in the receipt transaction.
    // Its primary read is the barrier; the history predicate is not unique and
    // cannot itself carry Mongo's single-document linearizability guarantee.
    store
        .database
        .collection::<Document>("sandbox_admissions")
        .find_one(doc! {"_id":subject.as_str()})
        .read_concern(ReadConcern::linearizable())
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .max_time(remaining(until)?)
        .projection(doc! {"_id":1})
        .session(&mut session)
        .await
        .map_err(snapshot_driver)?;
    if session.operation_time().is_none() {
        return Err(AccountStandingError::Unavailable);
    }
    // The causal session carries the barrier's operationTime as afterClusterTime,
    // so a majority status read cannot precede an already acknowledged receipt.
    store
        .records
        .find_one(subject_erasing_filter(subject))
        .read_concern(ReadConcern::majority())
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .max_time(remaining(until)?)
        .projection(doc! {"_id":0,"subject_hash":1,"active_subject_hash":1,"status":1})
        .session(&mut session)
        .await
        .map(|row| row.is_some())
        .map_err(snapshot_driver)
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn standing_reads_share_one_deadline_and_never_dispatch_unbounded_commands() {
    let until = Instant::now() + READ_BUDGET;
    assert_eq!(remaining(until).unwrap(), READ_BUDGET);
    tokio::time::advance(Duration::from_millis(1_100)).await;
    assert_eq!(remaining(until).unwrap(), Duration::from_millis(900));
    tokio::time::advance(Duration::from_micros(899_001)).await;
    assert_eq!(remaining(until), Err(AccountStandingError::Unavailable));
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(remaining(until), Err(AccountStandingError::Unavailable));
}

pub(super) fn snapshot_driver(error: mongodb::error::Error) -> AccountStandingError {
    AccountStandingError::Store(format!("account deletion persistence: {error}"))
}
