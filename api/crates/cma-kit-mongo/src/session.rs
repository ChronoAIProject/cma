//! Snapshot transaction options and a collectionless read barrier.
use mongodb::{
    bson::{doc, Document, Timestamp},
    error::{Error, Result},
    options::{ClientOptions, ReadConcern, WriteConcern},
    Client, ClientSession, Collection,
};
use std::time::Duration;

pub(crate) mod rules;
use rules::barrier_database;

/// Configure snapshot reads and majority writes on a session. The first
/// command sent with the session establishes its snapshot.
// formal: no decision — Apply the fixed transaction concerns to the supplied driver session.
pub async fn start_snapshot_transaction(session: &mut ClientSession) -> Result<()> {
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
}

/// Open on the client's configured application database. The literal
/// aggregate needs no collection permissions and lets index builds proceed
/// while the transaction holds its snapshot.
/// Clients without an application database skip the barrier.
// formal: core — Run the collectionless read only on an eligible configured database. | session::rules::barrier_database
pub async fn open(session: &mut ClientSession) -> Result<()> {
    let Some(database) = session
        .client()
        .default_database()
        .filter(|database| barrier_database(database.name()))
    else {
        return Ok(());
    };
    database
        .run_command(doc! {
            "aggregate": 1_i32,
            "pipeline": [{ "$documents": [doc! {}] }],
            "cursor": {},
        })
        .session(session)
        .await
        .map(|_| ())
}

/// Binds the database the barrier reads to the configured one. A connection
/// string's path (often only the authentication database) must never select it.
// formal: no decision — Set the configured database without altering credentials or other options.
pub fn bind(options: &mut ClientOptions, database: &str) {
    options.default_database = Some(database.to_owned());
}

#[derive(Debug)]
pub enum SnapshotReadError {
    Session(Error),
    Read(Error),
}

/// Read one document at the exact operation time used for commit reconciliation.
// formal: blocked — Send the caller's filter using the exact snapshot time and timeout. | mongodb | Session setup and the point-in-time read are driver effects. | topology_query::snapshot_lookup_preserves_the_requested_operation_time
pub async fn read_one_at(
    client: &Client,
    collection: &Collection<Document>,
    time: Timestamp,
    filter: Document,
    max_time: Duration,
) -> std::result::Result<Option<Document>, SnapshotReadError> {
    let mut snapshot = client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(SnapshotReadError::Session)?;
    collection
        .find_one(filter)
        .read_concern(ReadConcern::snapshot())
        .max_time(max_time)
        .session(&mut snapshot)
        .await
        .map_err(SnapshotReadError::Read)
}

/// System databases cannot host a transactional read; such a client skips the
/// barrier instead of failing every transaction it opens.
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_configured_database_overrides_a_connection_string_path() {
        let mut options =
            mongodb::options::ClientOptions::parse("mongodb://user:secret@localhost/admin")
                .await
                .unwrap();
        assert_eq!(options.default_database.as_deref(), Some("admin"));
        bind(&mut options, "fixture");
        assert_eq!(options.default_database.as_deref(), Some("fixture"));
        assert_eq!(
            options
                .credential
                .as_ref()
                .and_then(|credential| credential.source.as_deref()),
            Some("admin")
        );
    }

    #[test]
    fn system_databases_never_host_the_barrier() {
        for name in ["admin", "local", "config"] {
            assert!(!barrier_database(name), "{name}");
        }
        assert!(barrier_database("fixture"));
    }
}
