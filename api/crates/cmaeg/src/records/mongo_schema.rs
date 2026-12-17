#[path = "mongo_schema_predecessors.rs"]
mod predecessors;
use super::{create_fences::CREATE_FENCES, create_fences_floor, sender_stop};
use super::{
    failure, COLLECTIONS, CONNECTIONS, INTERACTIONS, MEDIA_CONTINUATIONS, MIGRATIONS, RECORDS,
    SESSIONS, THREAD_FENCES, WHATSAPP_FLOWS,
};
use crate::records::RecordError;
use crate::worker_credentials::mongo::{CUTOVERS, USES};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    Database, IndexModel,
};
pub(super) use predecessors::record_predecessors;

// Publication reads this same requirement into the immutable image's OCI label.
// Optional migration markers remain separate from the base startup contract.
pub const BASE_SCHEMA_VERSION: i32 = 2;

pub fn role(database: &str, migration: bool) -> Document {
    let grants:Vec<_>=COLLECTIONS.iter().map(|name|doc!{
        "resource":{"db":database,"collection":*name},
        "actions":if migration {vec!["find","insert","update","createCollection","collMod","createIndex","listIndexes"]} else if *name==MIGRATIONS {vec!["find"]} else {vec!["find","insert","update","remove","listIndexes"]}
    }).collect();
    let role = doc! {"createRole":if migration {"cma_eg_migrator"}else{"cma_eg_runtime"},"privileges":grants,"roles":[]};
    if migration {
        crate::migrations::migration_role(role, database)
    } else {
        role
    }
}
pub async fn verify(db: &Database) -> Result<(), RecordError> {
    verify_with_authority(
        db,
        cma_service_auth::mongodb_authority::MongoAuthorityMode::Isolated,
    )
    .await
}
pub async fn verify_with_authority(
    db: &Database,
    authority: cma_service_auth::mongodb_authority::MongoAuthorityMode,
) -> Result<(), RecordError> {
    let invalid = || RecordError::Rejected("gateway database credential is not isolated".into());
    let status = db
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(failure)?;
    if authority == cma_service_auth::mongodb_authority::MongoAuthorityMode::SharedSchema {
        cma_service_auth::mongodb_authority::verify_shared_schema(
            &status,
            db.name(),
            &role(db.name(), false),
        )
        .map_err(|_| invalid())?;
    } else {
        let info = status.get_document("authInfo").map_err(|_| invalid())?;
        if info
            .get_array("authenticatedUsers")
            .map_err(|_| invalid())?
            .len()
            != 1
        {
            return Err(invalid());
        }
        let mut grants =
            std::collections::BTreeMap::<String, std::collections::BTreeSet<String>>::new();
        for grant in info
            .get_array("authenticatedUserPrivileges")
            .map_err(|_| invalid())?
        {
            let grant = grant.as_document().ok_or_else(&invalid)?;
            let resource = grant.get_document("resource").map_err(|_| invalid())?;
            let collection = resource.get_str("collection").map_err(|_| invalid())?;
            if resource.len() != 2
                || resource.get_str("db").ok() != Some(db.name())
                || (!collection.is_empty()
                    && !COLLECTIONS.contains(&collection)
                    && !crate::activity::history::schema::COLLECTIONS.contains(&collection)
                    && ![
                        CREATE_FENCES,
                        THREAD_FENCES,
                        sender_stop::COLLECTION,
                        WHATSAPP_FLOWS,
                        "eg_automation_records",
                        MEDIA_CONTINUATIONS,
                        USES,
                        CUTOVERS,
                        crate::console::session_backend::schema::COLLECTION,
                    ]
                    .contains(&collection))
            {
                return Err(invalid());
            }
            for action in grant.get_array("actions").map_err(|_| invalid())? {
                let action = action.as_str().ok_or_else(&invalid)?;
                let allowed = if collection.is_empty() {
                    &["listCollections"][..]
                } else if crate::activity::history::schema::COLLECTIONS.contains(&collection) {
                    crate::activity::history::schema::runtime_actions(collection)
                } else if collection == USES {
                    &["find", "insert", "listIndexes"][..]
                } else if collection == CUTOVERS {
                    &["find", "listIndexes"][..]
                } else if [
                    CREATE_FENCES,
                    THREAD_FENCES,
                    sender_stop::COLLECTION,
                    WHATSAPP_FLOWS,
                    "eg_automation_records",
                ]
                .contains(&collection)
                {
                    sender_stop::RUNTIME_ACTIONS
                } else if collection != MIGRATIONS {
                    &["find", "insert", "update", "remove", "listIndexes"][..]
                } else {
                    &["find"][..]
                };
                if !allowed.contains(&action) {
                    return Err(invalid());
                }
                grants
                    .entry(collection.into())
                    .or_default()
                    .insert(action.into());
            }
        }
        for collection in COLLECTIONS {
            let required = if *collection == MIGRATIONS {
                &["find"][..]
            } else {
                &["find", "insert", "update", "remove", "listIndexes"][..]
            };
            if !required
                .iter()
                .all(|action| grants.get(*collection).is_some_and(|s| s.contains(*action)))
            {
                return Err(invalid());
            }
        }
    }
    let marker = db
        .collection::<Document>(MIGRATIONS)
        .find_one(doc! {"_id":"schema","version":BASE_SCHEMA_VERSION})
        .await
        .map_err(failure)?;
    if marker.is_none() {
        return Err(RecordError::Unavailable(
            "gateway schema migration required".into(),
        ));
    }
    let indexes: Vec<IndexModel> = db
        .collection::<Document>(INTERACTIONS)
        .list_indexes()
        .await
        .map_err(failure)?
        .try_collect()
        .await
        .map_err(failure)?;
    if !indexes.iter().any(|index| {
        index.keys == doc! {"expires_at":1}
            && index.options.as_ref().is_some_and(|options| {
                options.expire_after == Some(std::time::Duration::ZERO)
                    && options.partial_filter_expression.is_none()
            })
    }) {
        return Err(RecordError::Unavailable(
            "gateway interaction expiry index is required".into(),
        ));
    }
    Ok(())
}

/// Whether the additive channel guard validator/index has been installed.
pub async fn guard_migration_required(db: &Database) -> Result<bool, RecordError> {
    Ok(db
        .collection::<Document>(MIGRATIONS)
        .find_one(doc! {"_id":"github_channel_guard","version":1})
        .await
        .map_err(failure)?
        .is_none())
}
/// Independent optional migrations must preserve every supported marker.
pub(crate) fn migration_predecessors() -> Vec<Document> {
    predecessors::marker_predecessors()
}
pub(crate) fn migration_validator() -> Document {
    doc! {
        "$jsonSchema":{"bsonType":"object","additionalProperties":false,
            "required":["_id","version"],"properties":{
                "_id":{"bsonType":"string"},"version":{"enum":[1,2,3,4,5,6]}}},
        "$or":[{"_id":"schema","version":BASE_SCHEMA_VERSION},
            {"_id":"replicas","version":1},
            {"_id":"thread_fences","version":1},{"_id":"whatsapp_forms","version":1},
            {"_id":"media_continuations","version":1},{"_id":"worker_credentials","version":1},
            {"_id":"worker_tracking_cutover","version":1},
            {"_id":"github_channel_guard","version":1},
            {"_id":"channel_create_fences","version":1},
            {"_id":create_fences_floor::VALIDATOR_CHANGE,"version":{"$in":[1,2,3]}},
            {"_id":"github_integrations","version":{"$in":[1,2,3,4,5,6]}}]
    }
}
// Retain the original validator in immutable migration descriptions.
pub(crate) async fn migration_validator_for(db: &Database) -> mongodb::error::Result<Document> {
    if !cma_service_migrations::describing() {
        let extension = sender_stop::marker_validator();
        // Keep the stronger catalog after a DDL acknowledgement is lost, even
        // before its marker. Only the runner's migration role can read the catalog.
        if sender_stop::marker_installed(db).await?
            || ((cma_service_migrations::inspecting() || cma_service_migrations::applying())
                && sender_stop::has_validator(db, MIGRATIONS, &extension).await?)
        {
            return Ok(extension);
        }
    }
    Ok(migration_validator())
}

pub(super) fn record_validator(protected: bool) -> Document {
    let mut record_validator = doc! {"$jsonSchema":{"bsonType":"object","additionalProperties":false,"required":["_id","owner","blob","version","schema_version"],"properties":{
    "_id":{"bsonType":"string"},"owner":{"bsonType":"string","minLength":1,"maxLength":512},"blob":{"bsonType":"binData"},"version":{"bsonType":"long","minimum":1},"schema_version":{"enum":[1]},"guard_revision":{"bsonType":"long","minimum":0}}}};
    record_validator
        .get_document_mut("$jsonSchema")
        .unwrap()
        .get_document_mut("properties")
        .unwrap()
        .insert("replica", super::replica_schema::projection_schema());
    if protected {
        let schema = record_validator.get_document_mut("$jsonSchema").unwrap();
        schema
            .get_array_mut("required")
            .unwrap()
            .push("guard_revision".into());
        schema
            .get_document_mut("properties")
            .unwrap()
            .insert("guard_revision", doc! {"bsonType":"long","minimum":1});
    }
    record_validator
}

pub async fn migrate(db: &Database) -> Result<(), RecordError> {
    cma_service_migrations::marker(
        db,
        MIGRATIONS,
        "schema",
        "version",
        &[1, 2],
        BASE_SCHEMA_VERSION,
    )
    .await
    .map_err(failure)?;
    cma_service_migrations::marker(db, MIGRATIONS, "github_channel_guard", "version", &[1], 1)
        .await
        .map_err(failure)?;
    cma_service_auth::browser::migrate(db, SESSIONS)
        .await
        .map_err(failure)?;
    let ordinary = record_validator(false);
    let mut interaction_validator = ordinary.clone();
    let interaction_schema = interaction_validator
        .get_document_mut("$jsonSchema")
        .unwrap();
    interaction_schema
        .get_array_mut("required")
        .unwrap()
        .push("expires_at".into());
    interaction_schema
        .get_document_mut("properties")
        .unwrap()
        .insert("expires_at", doc! {"bsonType":"date"});
    let catalog = migration_validator_for(db).await.map_err(failure)?;
    for (name, validator) in [
        (MIGRATIONS, catalog),
        (CONNECTIONS, ordinary.clone()),
        (INTERACTIONS, interaction_validator),
    ] {
        let predecessors = if name == MIGRATIONS {
            predecessors::marker_predecessors()
        } else {
            predecessors::record_predecessors(&validator)
        };
        cma_service_migrations::collection_with_predecessors(
            db,
            name,
            validator,
            true,
            predecessors,
        )
        .await
        .map_err(failure)?;
    }
    let predecessors = predecessors::record_predecessors(&ordinary);
    let protected = record_validator(true);
    cma_service_migrations::collection_with_guarded_replacement(
        db,
        RECORDS,
        ordinary,
        true,
        predecessors,
        Some(&protected),
        |validator| async move {
            create_fences_floor::upgrade_legacy_validator(db, validator)
                .await
                .map_err(mongodb::error::Error::custom)
        },
    )
    .await
    .map_err(failure)?;
    for name in [RECORDS, CONNECTIONS, INTERACTIONS] {
        cma_service_migrations::indexes(
            db,
            name,
            vec![IndexModel::builder().keys(doc! {"owner":1,"_id":1}).build()],
        )
        .await
        .map_err(failure)?;
    }
    cma_service_migrations::indexes(
        db,
        INTERACTIONS,
        vec![IndexModel::builder()
            .keys(doc! {"expires_at":1})
            .options(
                IndexOptions::builder()
                    .expire_after(std::time::Duration::ZERO)
                    .build(),
            )
            .build()],
    )
    .await
    .map_err(failure)?;
    cma_service_migrations::update(
        db,
        MIGRATIONS,
        doc! {"_id":"schema"},
        doc! {"$set":{"version":BASE_SCHEMA_VERSION}},
        true,
        false,
    )
    .await
    .map_err(failure)?;
    cma_service_migrations::update(
        db,
        MIGRATIONS,
        doc! {"_id":"github_channel_guard"},
        doc! {"$set":{"version":1}},
        true,
        false,
    )
    .await
    .map_err(failure)?;
    Ok(())
}
