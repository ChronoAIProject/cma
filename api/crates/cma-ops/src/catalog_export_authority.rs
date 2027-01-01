//! Scope for a read-only Home Backup catalog export.

use mongodb::{
    bson::{doc, Document},
    Database,
};

use crate::decisions::{catalog_action_allowed, catalog_grant_actions};

// formal: core — Project the database and ordered collection scope into BSON grants. | decisions::catalog_grant_actions
pub fn role(database: &str, collections: &[&str]) -> Document {
    let collection = catalog_grant_actions(true);
    let database_metadata = catalog_grant_actions(false);
    let collection_actions: Vec<_> = std::iter::once(collection.first)
        .chain(collection.second)
        .collect();
    let database_actions: Vec<_> = std::iter::once(database_metadata.first)
        .chain(database_metadata.second)
        .collect();
    let mut grants: Vec<_> = collections.iter().map(|name| {
        doc! {"resource": {"db": database, "collection": *name}, "actions": collection_actions.clone()}
    }).collect();
    grants.push(doc! {"resource": {"db": database, "collection": ""}, "actions": database_actions});
    doc! {"createRole": "cma_home_backup_catalog_reader", "privileges": grants, "roles": []}
}

// formal: core — Check the shared MongoDB authority and decode BSON grants before applying the exact action rule. | decisions::catalog_action_allowed
pub fn validate(
    status: &Document,
    database: &str,
    collections: &[&str],
) -> Result<(), &'static str> {
    const DENIED: &str = "catalog_export_authority_refused";
    cma_service_auth::mongodb_authority::verify_shared_schema(
        status,
        database,
        &role(database, collections),
    )
    .map_err(|_| DENIED)?;
    for grant in status
        .get_document("authInfo")
        .map_err(|_| DENIED)?
        .get_array("authenticatedUserPrivileges")
        .map_err(|_| DENIED)?
    {
        let grant = grant.as_document().ok_or(DENIED)?;
        let resource = grant.get_document("resource").map_err(|_| DENIED)?;
        let collection = resource.get_str("collection").map_err(|_| DENIED)?;
        for action in grant.get_array("actions").map_err(|_| DENIED)? {
            let action = action.as_str().ok_or(DENIED)?;
            if !catalog_action_allowed(collections, collection, action) {
                return Err(DENIED);
            }
        }
    }
    Ok(())
}

// formal: blocked — MongoDB connectionStatus supplies BSON privileges to validate and the proved catalog_action_allowed rule. | mongo_boundary::catalog_export_verifies_the_returned_connection_authority
pub async fn verify(database: &Database, collections: &[&str]) -> Result<(), &'static str> {
    let status = database
        .run_command(doc! {"connectionStatus": 1, "showPrivileges": true})
        .await
        .map_err(|_| "catalog_export_authority_refused")?;
    validate(&status, database.name(), collections)
}
