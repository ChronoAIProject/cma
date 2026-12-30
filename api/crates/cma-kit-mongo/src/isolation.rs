//! Decode effective MongoDB privileges for caller-supplied schema policy.
use mongodb::{
    bson::{doc, Document},
    Database,
};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("isolation_spec.rs");

pub(crate) mod admission;

// formal: blocked — Read current effective privileges through the driver. | migration_contract::isolation_refuses_foreign_or_malformed_resources
pub async fn read_connection_authority(database: &Database) -> mongodb::error::Result<Document> {
    database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
}

// formal: blocked — Apply the caller's exception and policy callbacks in order, and return only a complete valid grant set. | isolation::isolated_grants_project_only_admitted_collections
pub fn isolated_grants(
    status: &Document,
    database: &str,
    accepted_exception: impl Fn(&Document) -> bool,
    allowed_collection: impl Fn(&str) -> bool,
    allowed_action: impl Fn(&str, &str) -> bool,
) -> Option<BTreeMap<String, BTreeSet<String>>> {
    let info = status.get_document("authInfo").ok()?;
    if !admission::single_authenticated_account(info.get_array("authenticatedUsers").ok()?.len()) {
        return None;
    }
    let mut grants = BTreeMap::<String, BTreeSet<String>>::new();
    for grant in info.get_array("authenticatedUserPrivileges").ok()? {
        let grant = grant.as_document()?;
        if accepted_exception(grant) {
            continue;
        }
        let resource = grant.get_document("resource").ok()?;
        let collection = admission::scoped_collection(
            resource.len(),
            resource.get_str("db").ok(),
            database,
            resource.get_str("collection").ok(),
        )?;
        if !allowed_collection(collection) {
            return None;
        }
        for action in grant.get_array("actions").ok()? {
            let action = action.as_str()?;
            if !allowed_action(collection, action) {
                return None;
            }
            grants
                .entry(collection.into())
                .or_default()
                .insert(action.into());
        }
    }
    Some(grants)
}

/// Rule — A database resource carries exactly two fields and names the caller's database.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures exact_database_scope_rule(fields, supplied, database, allowed)))]
pub fn exact_database_scope(fields: usize, supplied: Option<&str>, database: &str) -> bool {
    fields == 2
        && match supplied {
            Some(name) => name == database,
            None => false,
        }
}
