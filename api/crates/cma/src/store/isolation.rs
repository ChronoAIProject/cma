//! Agent Manager's exact schema authority. Legacy names retain existing data IDs.
use super::retained_consents;
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    Database,
};
use std::collections::{BTreeMap, BTreeSet};
mod observation;
#[cfg(test)]
use observation::validate_observation_grants;
pub(crate) use observation::verify_observation;
mod collections;
mod optional_collections;
pub(crate) mod replicas;
pub(crate) use collections::COLLECTIONS;
pub(crate) use optional_collections::OPTIONAL_COLLECTIONS;
const USAGE_PROJECTIONS: &str = super::migrations::usage_projections::COLLECTION;
const USAGE_PROJECTION_ACTIONS: &[&str] = &["find", "insert", "remove", "listIndexes"];
mod measured;
#[cfg(test)]
use measured::MEASURED_CUSTODY;
use measured::{MEASURED_APPEND_ONLY, MEASURED_MANIFESTS};
pub(super) const MEASURED_MANIFEST_ACTIONS: &[&str] = &["find", "insert", "update", "listIndexes"];
pub(super) const MEASURED_CUSTODY_ACTIONS: &[&str] = &["find", "insert", "listIndexes"];
const MIGRATION_COLLECTION: &str = "agent_manager_migrations";
const MIGRATION_ACTIONS: &[&str] = &["find", "insert", "update", "createCollection"];
const LIFECYCLE_MIGRATION_LEDGER: &str = cma_service_migrations::atomic_lifecycle::LEDGER;
// Existing AM stores initialize their own indexes and schemas at startup.
// These privileges confer no access to EG/IM (or legacy gateway) collections.
const ACTIONS: &[&str] = &[
    "find",
    "insert",
    "update",
    "remove",
    "createCollection",
    "createIndex",
    "listIndexes",
    "collMod",
];
// The Activity operation roles add metadata reads and, for build mode, ledger
// writes. Ordinary startup keeps the original runtime role below.
const ACTIVITY_INSPECTION_ACTIONS: &[&str] = &["collStats"];
#[cfg(test)]
pub(crate) fn activity_index_inspection_role(database: &str) -> Document {
    role_with_index_operation(database, &["activity"], false, true)
}

#[cfg(test)]
pub(crate) fn activity_index_job_role(database: &str) -> Document {
    role_with_index_operation(database, &["activity"], true, true)
}

mod runtime_role;
pub(crate) use runtime_role::role;
use runtime_role::{required_role, role_with_index_operation};

pub(crate) fn validate(status: &Document, database: &str) -> Result<(), StoreError> {
    validate_index_role(status, database, &[], false)
}

#[cfg(test)]
pub(crate) fn validate_activity_index_inspection(
    status: &Document,
    database: &str,
) -> Result<(), StoreError> {
    validate_index_role(status, database, &["activity"], false)
}

#[cfg(test)]
pub(crate) fn validate_activity_index_job(
    status: &Document,
    database: &str,
) -> Result<(), StoreError> {
    validate_index_role(status, database, &["activity"], true)
}

fn validate_index_role(
    status: &Document,
    database: &str,
    metadata_collections: &[&str],
    migration_ledger: bool,
) -> Result<(), StoreError> {
    let denied = || {
        StoreError::Unavailable(
            "Agent Manager database credential is not isolated to its schema".into(),
        )
    };
    let info = status.get_document("authInfo").map_err(|_| denied())?;
    if info
        .get_array("authenticatedUsers")
        .map_err(|_| denied())?
        .len()
        != 1
    {
        return Err(denied());
    }
    let mut grants = BTreeMap::<String, BTreeSet<String>>::new();
    for grant in info
        .get_array("authenticatedUserPrivileges")
        .map_err(|_| denied())?
    {
        let grant = grant.as_document().ok_or_else(&denied)?;
        // Account erasure reads the server's transaction lifetime.
        if cma_service_auth::mongodb_authority::is_readonly_get_parameter_privilege(grant) {
            continue;
        }
        let resource = grant.get_document("resource").map_err(|_| denied())?;
        let collection = resource.get_str("collection").map_err(|_| denied())?;
        if resource.len() != 2
            || resource.get_str("db").ok() != Some(database)
            || (!collection.is_empty()
                && !COLLECTIONS.contains(&collection)
                && !replicas::COLLECTIONS.contains(&collection)
                && (!migration_ledger || collection != MIGRATION_COLLECTION)
                && collection != super::provenance_progress::COLLECTION)
        {
            return Err(denied());
        }
        for action in grant.get_array("actions").map_err(|_| denied())? {
            let action = action.as_str().ok_or_else(&denied)?;
            if !(if collection.is_empty() {
                action == "listCollections"
            } else if collection == super::provenance_progress::COLLECTION {
                super::provenance_progress::ACTIONS.contains(&action)
            } else if collection == USAGE_PROJECTIONS {
                USAGE_PROJECTION_ACTIONS.contains(&action)
            } else if MEASURED_APPEND_ONLY.contains(&collection) {
                MEASURED_CUSTODY_ACTIONS.contains(&action)
            } else if collection == MEASURED_MANIFESTS {
                MEASURED_MANIFEST_ACTIONS.contains(&action)
            } else if collection == retained_consents::COLLECTION {
                retained_consents::ACTIONS.contains(&action)
            } else if migration_ledger && collection == MIGRATION_COLLECTION {
                MIGRATION_ACTIONS.contains(&action)
            } else {
                runtime_role::actions_for(collection).contains(&action)
                    || (metadata_collections.contains(&collection)
                        && ACTIVITY_INSPECTION_ACTIONS.contains(&action))
                    || (collection == "binding_conversations" && action == "dropIndex")
            }) {
                return Err(denied());
            }
            grants
                .entry(collection.into())
                .or_default()
                .insert(action.into());
        }
    }
    if grants
        .get(super::provenance_progress::COLLECTION)
        .is_some_and(|actions| {
            !super::provenance_progress::ACTIONS
                .iter()
                .all(|action| actions.contains(*action))
        })
    {
        return Err(denied());
    }
    if grants
        .get(retained_consents::COLLECTION)
        .is_some_and(|actions| {
            !retained_consents::ACTIONS
                .iter()
                .all(|action| actions.contains(*action))
        })
    {
        return Err(denied());
    }
    if grants.get(USAGE_PROJECTIONS).is_some_and(|actions| {
        !USAGE_PROJECTION_ACTIONS
            .iter()
            .all(|action| actions.contains(*action))
    }) {
        return Err(denied());
    }
    if !measured::complete(&grants)
        || !COLLECTIONS.iter().all(|name| {
            *name == retained_consents::COLLECTION
                || *name == MEASURED_MANIFESTS
                || *name == USAGE_PROJECTIONS
                || MEASURED_APPEND_ONLY.contains(name)
                || (OPTIONAL_COLLECTIONS.contains(name) && !grants.contains_key(*name))
                || runtime_role::actions_for(name)
                    .iter()
                    .all(|action| grants.get(*name).is_some_and(|s| s.contains(*action)))
        })
        || !metadata_collections.iter().all(|collection| {
            grants.get(*collection).is_some_and(|actions| {
                ACTIVITY_INSPECTION_ACTIONS
                    .iter()
                    .all(|action| actions.contains(*action))
            })
        })
        || (migration_ledger
            && !grants.get(MIGRATION_COLLECTION).is_some_and(|actions| {
                MIGRATION_ACTIONS
                    .iter()
                    .all(|action| actions.contains(*action))
            }))
        || !grants
            .get("binding_conversations")
            .is_some_and(|actions| actions.contains("dropIndex"))
    {
        return Err(denied());
    }
    Ok(())
}
#[cfg(test)]
pub(crate) async fn verify(database: &Database) -> Result<(), StoreError> {
    verify_with_authority(
        database,
        cma_service_auth::mongodb_authority::MongoAuthorityMode::Isolated,
    )
    .await
}

pub(crate) async fn verify_with_authority(
    database: &Database,
    authority: cma_service_auth::mongodb_authority::MongoAuthorityMode,
) -> Result<(), StoreError> {
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| {
            StoreError::Unavailable("cannot verify Agent Manager schema authority".into())
        })?;
    match authority {
        cma_service_auth::mongodb_authority::MongoAuthorityMode::Isolated => {
            validate(&status, database.name())
        }
        cma_service_auth::mongodb_authority::MongoAuthorityMode::SharedSchema => {
            cma_service_auth::mongodb_authority::verify_shared_schema(
                &status,
                database.name(),
                &required_role(database.name()),
            )
            .map_err(|error| StoreError::Unavailable(error.into()))
        }
    }
}

pub(crate) fn verify_index_operation_authority(
    status: &Document,
    database: &str,
    authority: cma_service_auth::mongodb_authority::MongoAuthorityMode,
    collections: &[&str],
    build: bool,
) -> Result<(), StoreError> {
    if collections.is_empty()
        || collections
            .iter()
            .any(|name| *name == LIFECYCLE_MIGRATION_LEDGER || !COLLECTIONS.contains(name))
    {
        return Err(StoreError::Unavailable(
            "index operation collection is outside the AM schema".into(),
        ));
    }
    let role = role_with_index_operation(database, collections, build, false);
    match authority {
        cma_service_auth::mongodb_authority::MongoAuthorityMode::Isolated => {
            validate_index_role(status, database, collections, build)
        }
        cma_service_auth::mongodb_authority::MongoAuthorityMode::SharedSchema => {
            cma_service_auth::mongodb_authority::verify_shared_schema(status, database, &role)
                .map_err(|error| StoreError::Unavailable(error.into()))?;
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "agent_lifecycle_contract.rs"]
pub(super) mod agent_lifecycle_contract;
#[cfg(test)]
#[path = "isolation/allocation_tests.rs"]
mod allocation_tests;
#[cfg(test)]
#[path = "lifecycle_children_contract.rs"]
mod lifecycle_children_contract;
#[cfg(test)]
#[path = "isolation/measured_tests.rs"]
mod measured_tests;
#[cfg(test)]
#[path = "profile_internal_contract.rs"]
mod profile_internal_contract;
#[cfg(test)]
mod segments;
#[cfg(test)]
#[path = "shared_schema_contract.rs"]
mod shared_schema_contract;
#[cfg(test)]
mod tests;
