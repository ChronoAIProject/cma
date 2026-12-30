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

/// Read effective privileges for index operations with a five-second server limit.
// formal: blocked — Send the bounded connectionStatus command and forward the driver's reply or refusal. | isolation::bounded_index_authority_query_preserves_wire_shape_and_refusal
pub async fn read_index_operation_authority(
    database: &Database,
) -> mongodb::error::Result<Document> {
    database
        .run_command(doc! {
            "connectionStatus": 1_i32,
            "showPrivileges": true,
            "maxTimeMS": 5_000_i32,
        })
        .await
}

/// Rule — Every requested index target must belong to the allowed schema and differ from the excluded collection.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    index_operation_targets_rule(requested, allowed, excluded, admitted)
))]
pub fn index_operation_targets_admitted(
    requested: &[&str],
    allowed: &[&str],
    excluded: &str,
) -> bool {
    if requested.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= requested.len(), requested.len() > 0,
            forall |i: int| 0 <= i < index ==> #[trigger] requested@[i]@ != excluded@
                && exists |j: int| 0 <= j < allowed@.len()
                    && #[trigger] allowed@[j]@ == requested@[i]@,
        decreases requested.len() - index
    ))]
    while index < requested.len() {
        let target = requested[index];
        if target == excluded
            || crate::migrations::rules::migration_position(allowed, target).is_none()
        {
            return false;
        }
        index += 1;
    }
    true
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
