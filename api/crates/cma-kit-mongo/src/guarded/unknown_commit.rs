use bson::{Document, Timestamp};
use mongodb::{
    error::Result,
    options::{ReadConcern, ReadPreference},
    Client, ClientSession, Collection,
};
use std::time::Duration;

use super::unknown_commit_rules::{unknown_commit_read, UnknownCommitRead};

/// Return the observed postimage for an unknown commit. Absence and a missing
/// causal anchor both leave the write unconfirmed.
// formal: blocked — Read a lost commit's postimage under a majority read barrier. | MongoDB session and find | unknown_commit_read requires the commit's time before I/O and permits only the observed row as evidence. | unknown_commit_readback::unknown_commit_requires_an_anchored_read
pub async fn read_after_unknown_commit(
    client: &Client,
    collection: &Collection<Document>,
    operation_time: Option<Timestamp>,
    filter: Document,
    max_time: Duration,
) -> Result<Option<Document>> {
    let UnknownCommitRead::ReadAt(at) =
        unknown_commit_read(operation_time, None::<Option<Document>>)
    else {
        return Ok(None);
    };

    let mut session = causal_session_at(client, at).await?;
    let row = collection
        .find_one(filter)
        .read_concern(ReadConcern::majority())
        .selection_criteria(ReadPreference::Primary.into())
        .max_time(max_time)
        .session(&mut session)
        .await?;

    match unknown_commit_read(operation_time, Some(row)) {
        UnknownCommitRead::Observed(row) => Ok(Some(row)),
        UnknownCommitRead::ReadAt(_) | UnknownCommitRead::Unclear => Ok(None),
    }
}

/// Open an exact snapshot for related witness reads of one unknown commit.
// formal: blocked — Open a snapshot at a lost commit's operation time. | MongoDB snapshot session | unknown_commit_read requires the original time before opening the driver snapshot. | unknown_commit_readback::unknown_commit_requires_an_anchored_read
pub async fn start_unknown_commit_snapshot(
    client: &Client,
    operation_time: Option<Timestamp>,
) -> Result<Option<ClientSession>> {
    let UnknownCommitRead::ReadAt(at) = unknown_commit_read(operation_time, None::<Option<()>>)
    else {
        return Ok(None);
    };
    client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map(Some)
}

/// Start a read transaction whose first snapshot read observes at least the
/// unknown commit's operation time. The caller owns its final acknowledgement.
// formal: blocked — Start the causally anchored read-only reconciliation transaction. | MongoDB causal session and snapshot transaction | unknown_commit_read selects the operation time and the caller holds the session for its exact reads and commit. | unknown_commit_readback::unknown_commit_requires_an_anchored_read
pub async fn start_unknown_commit_transaction(
    client: &Client,
    operation_time: Option<Timestamp>,
) -> Result<Option<ClientSession>> {
    let UnknownCommitRead::ReadAt(at) = unknown_commit_read(operation_time, None::<Option<()>>)
    else {
        return Ok(None);
    };
    let mut session = causal_session_at(client, at).await?;
    crate::session::start_snapshot_transaction(&mut session).await?;
    Ok(Some(session))
}

/// Open the causal session for an unknown commit whose witnesses are read by
/// a caller-owned majority cursor.
// formal: blocked — Open a causal session only at a lost commit's operation time. | MongoDB session | unknown_commit_read selects the operation time before the caller reads its majority cursor. | unknown_commit_readback::unknown_commit_requires_an_anchored_read
pub async fn start_unknown_commit_causal_session(
    client: &Client,
    operation_time: Option<Timestamp>,
) -> Result<Option<ClientSession>> {
    let UnknownCommitRead::ReadAt(at) = unknown_commit_read(operation_time, None::<Option<()>>)
    else {
        return Ok(None);
    };
    causal_session_at(client, at).await.map(Some)
}

// formal: blocked — Start a causal session and advance it to the supplied operation time. | MongoDB driver | The caller supplies the lower bound selected by unknown_commit_read. | unknown_commit_readback::unknown_commit_requires_an_anchored_read
async fn causal_session_at(client: &Client, at: Timestamp) -> Result<ClientSession> {
    let mut session = client.start_session().causal_consistency(true).await?;
    session.advance_operation_time(at);
    Ok(session)
}
