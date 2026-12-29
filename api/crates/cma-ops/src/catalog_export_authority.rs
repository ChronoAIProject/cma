//! Scope for a read-only Home Backup catalog export.

use mongodb::{
    bson::{doc, Document},
    Database,
};

// formal: open — Project the exact caller collection scope into the MongoDB role document. | role
pub fn role(database: &str, collections: &[&str]) -> Document {
    let mut grants: Vec<_> = collections.iter().map(|name| {
        doc! {"resource": {"db": database, "collection": *name}, "actions": ["find", "listIndexes"]}
    }).collect();
    grants.push(
        doc! {"resource": {"db": database, "collection": ""}, "actions": ["listCollections"]},
    );
    doc! {"createRole": "cma_home_backup_catalog_reader", "privileges": grants, "roles": []}
}

// formal: open — Reject each extra grant using BSON and the shared MongoDB authority checker. | validate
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
            if !(if collection.is_empty() {
                action == "listCollections"
            } else {
                collections.contains(&collection) && ["find", "listIndexes"].contains(&action)
            }) {
                return Err(DENIED);
            }
        }
    }
    Ok(())
}

pub async fn verify(database: &Database, collections: &[&str]) -> Result<(), &'static str> {
    let status = database
        .run_command(doc! {"connectionStatus": 1, "showPrivileges": true})
        .await
        .map_err(|_| "catalog_export_authority_refused")?;
    validate(&status, database.name(), collections)
}
