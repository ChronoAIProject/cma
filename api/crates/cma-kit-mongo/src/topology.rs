//! Replica-set and server-version requirements shared by consistent readers.
use std::future::Future;

use mongodb::{
    bson::{Bson, Document},
    Database,
};

pub mod check;
mod query;

use check::{check_transaction_server, TopologyRefusal, SNAPSHOT_READ_MIN_WIRE_VERSION};

#[cfg(verus_keep_ghost)]
include!("topology_spec.rs");

const STANDALONE: &str = "transactions require a replica set or mongos";

pub enum TopologyError {
    Query(mongodb::error::Error),
    Unsupported(String),
}

// formal: core — Forward the database and the default standalone diagnostic through the checked hello command. | topology::query::hello_command
pub fn require_transaction_topology(
    database: &Database,
) -> impl Future<Output = Result<(), TopologyError>> + Send + '_ {
    require_transaction_topology_with_standalone_message(database, STANDALONE)
}

/// Validate the topology and use the caller's diagnostic text for standalone servers.
// formal: core — Query the database with the hello command, preserve driver query errors, and report topology refusals as unsupported. | driver boundary | Send the specified command on the borrowed database when polled. Apply the reply rule and map its two error layers to the public variants. | topology::query::hello_command
pub fn require_transaction_topology_with_standalone_message<'a>(
    database: &'a Database,
    standalone: &'a str,
) -> impl Future<Output = Result<(), TopologyError>> + Send + 'a {
    let (name, value) = query::hello_command();
    async move {
        let mut command = Document::new();
        command.insert(name, value);
        let reply = database.run_command(command).await;
        let validation = query::check_hello_reply(reply, |reply| validate(&reply, standalone))
            .map_err(TopologyError::Query)?;
        validation.map_err(TopologyError::Unsupported)
    }
}

// formal: core — Forward the hello reply and default standalone diagnostic to the topology rule. | topology::check::check_transaction_server
pub fn validate_transaction_server(reply: &Document) -> Result<(), String> {
    validate(reply, STANDALONE)
}

// formal: core — Extract hello fields, check topology before wire version, and format the selected refusal. | topology::check::check_transaction_server
fn validate(reply: &Document, standalone: &str) -> Result<(), String> {
    let has_set_name = reply.get_str("setName").is_ok();
    let msg = reply.get_str("msg").ok();
    let max_wire_version = match reply.get("maxWireVersion") {
        Some(Bson::Int32(version)) => Some(i64::from(*version)),
        Some(Bson::Int64(version)) => Some(*version),
        _ => None,
    };
    match check_transaction_server(has_set_name, msg, max_wire_version) {
        Ok(()) => Ok(()),
        Err(TopologyRefusal::Standalone) => Err(standalone.into()),
        Err(TopologyRefusal::MissingMaxWireVersion) => {
            Err("MongoDB did not report a usable maxWireVersion".into())
        }
        Err(TopologyRefusal::UnsupportedMaxWireVersion(version)) => Err(format!(
            "snapshot reads require MongoDB 5.0 or later (maxWireVersion >= {SNAPSHOT_READ_MIN_WIRE_VERSION}); server reported {version}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn transaction_server_requires_topology_and_snapshot_support() {
        assert!(
            validate_transaction_server(&doc! { "setName": "rs0", "maxWireVersion": 13_i32 })
                .is_ok()
        );
        assert!(
            validate_transaction_server(&doc! { "msg": "isdbgrid", "maxWireVersion": 25_i64 })
                .is_ok()
        );

        let standalone =
            validate_transaction_server(&doc! { "maxWireVersion": 25_i32 }).unwrap_err();
        assert!(standalone.contains("replica set or mongos"));
        let old = validate_transaction_server(&doc! { "setName": "rs0", "maxWireVersion": 12_i32 })
            .unwrap_err();
        assert!(old.contains("MongoDB 5.0 or later"));
        let missing = validate_transaction_server(&doc! { "setName": "rs0" }).unwrap_err();
        assert!(missing.contains("maxWireVersion"));
    }
}
