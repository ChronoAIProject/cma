//! Explicit read-only audit for a selected collection's persisted version contract.

use crate::config::effective::operator;
use mongodb::{options::ClientOptions, Client};
use serde_json::{json, Value};
use std::time::Duration;

use super::refuse_unknown_versions;

const COMMAND: &str = "--migration-audit-document-schemas";

pub(in crate::store) async fn audit_command(
    arguments: &[String],
) -> Option<Result<Value, &'static str>> {
    let (command, collections) = arguments.split_first()?;
    if command != COMMAND {
        return None;
    }
    Some(audit(collections).await)
}

async fn audit(collections: &[String]) -> Result<Value, &'static str> {
    if collections.is_empty()
        || collections.iter().any(|name| {
            name.is_empty()
                || name.starts_with("system.")
                || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    {
        return Err("supply one or more collection names");
    }
    let name =
        operator::read(&operator::CHRONO_MONGODB_DATABASE).map_err(|_| "database is required")?;
    if name.is_empty()
        || name.len() > 63
        || name
            .chars()
            .any(|c| c.is_whitespace() || "/\\.\"$\0".contains(c))
    {
        return Err("invalid database name");
    }
    let uri =
        operator::read(&operator::CHRONO_MONGODB_URI).map_err(|_| "database URI is required")?;
    let mut options = ClientOptions::parse(uri)
        .await
        .map_err(|_| "invalid database configuration")?;
    options.server_selection_timeout = Some(Duration::from_secs(5));
    options.connect_timeout = Some(Duration::from_secs(5));
    let client = Client::with_options(options).map_err(|_| "invalid database configuration")?;
    let database = client.database(&name);
    let names = database
        .list_collection_names()
        .await
        .map_err(|_| "cannot list audit collections")?;
    if collections
        .iter()
        .any(|candidate| !names.contains(candidate))
    {
        return Err("an audit collection does not exist");
    }
    let selected: Vec<_> = collections.iter().map(String::as_str).collect();
    refuse_unknown_versions(&database, &selected)
        .await
        .map_err(|error| match error {
            layer2_core::StoreError::Malformed(_) => "audit found an unsupported document schema",
            _ => "document schema audit could not complete",
        })?;
    if selected.contains(&"agents") {
        crate::store::agent_log_segments::schema::verify(&database)
            .await
            .map_err(|_| "Agent log segment schema audit failed")?;
    }
    Ok(json!({"verification_passed": true, "collections": selected, "writes": false}))
}
