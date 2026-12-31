//! Snapshot transaction options and a collectionless read barrier.
use mongodb::{
    bson::doc,
    error::Result,
    options::{ClientOptions, ReadConcern, WriteConcern},
    ClientSession,
};

pub(crate) mod rules;
use rules::barrier_database;

/// Configure snapshot reads and majority writes on a session. The first
/// command sent with the session establishes its snapshot.
// formal: blocked — Await MongoDB's start_transaction with the fixed snapshot and majority concerns. The opener uses barrier_database for database admission. | snapshot_session_binds_one_application_database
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
// formal: blocked — Run the collectionless read only on an eligible configured database. The rule is barrier_database. | snapshot_session_binds_one_application_database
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
// formal: blocked — Copy the configured database to driver options without altering credentials. The session opener checks barrier_database. | snapshot_session_binds_one_application_database
pub fn bind(options: &mut ClientOptions, database: &str) {
    options.default_database = Some(database.to_owned());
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
