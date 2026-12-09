//! Optional persistent custody; ordinary Gateway schema/startup never requires it.
use super::{failure, MongoRecords, RecordError, MIGRATIONS, WHATSAPP_FLOWS};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Database, IndexModel,
};
pub fn role(database: &str, migration: bool) -> Document {
    let mut privileges = vec![
        doc! {"resource":{"db":database,"collection":WHATSAPP_FLOWS},"actions":if migration {
            vec!["find","insert","update","createCollection","collMod","createIndex","listIndexes"]
        } else {vec!["find","insert","update","listIndexes"]}},
    ];
    if migration {
        privileges.push(doc! {"resource":{"db":database,"collection":MIGRATIONS},"actions":["find","insert","update","collMod"]});
    }
    doc! {"createRole":if migration {"cma_eg_whatsapp_forms_migrator"} else {"cma_eg_whatsapp_forms_runtime"},"privileges":privileges,"roles":[]}
}
pub(super) fn indexes_valid(indexes: &[IndexModel]) -> bool {
    indexes.len() == 2
        && indexes.iter().all(|i| {
            i.options.as_ref().is_none_or(|o| {
                o.expire_after.is_none()
                    && o.partial_filter_expression.is_none()
                    && o.sparse != Some(true)
            })
        })
        && indexes.iter().any(|i| i.keys == doc! {"_id":1})
        && indexes.iter().any(|i| {
            i.keys == doc! {"owner":1,"_id":1}
                && i.options.as_ref().is_none_or(|o| o.unique != Some(true))
        })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhatsappFlowsReadiness {
    Ready,
    Unprovisioned,
    Unavailable,
}

pub(super) fn grants_cover_whatsapp_flows(status: &Document, database: &str) -> Option<bool> {
    let grants = status
        .get_document("authInfo")
        .ok()?
        .get_array("authenticatedUserPrivileges")
        .ok()?;
    let mut covers = false;
    for grant in grants {
        let grant = grant.as_document()?;
        let r = grant.get_document("resource").ok()?;
        let actions = grant.get_array("actions").ok()?;
        if actions.iter().any(|a| a.as_str().is_none()) {
            return None;
        }
        if r.get_bool("anyResource").ok() == Some(true) {
            covers = true;
        } else if r.len() == 2 {
            let (db, collection) = (r.get_str("db").ok()?, r.get_str("collection").ok()?);
            let db_matches = db == database || db.is_empty();
            let col_matches = collection == WHATSAPP_FLOWS
                || (collection.is_empty()
                    && actions
                        .iter()
                        .any(|a| a.as_str() != Some("listCollections")));
            covers |= db_matches && col_matches;
        } else if r.get_bool("cluster").ok() == Some(true) {
            continue;
        } else {
            return None;
        }
    }
    Some(covers)
}

impl MongoRecords {
    /// Distinguish positively unprovisioned clusters from transient or partial probe failures.
    pub(crate) async fn whatsapp_flows_readiness(&self) -> WhatsappFlowsReadiness {
        let Ok(status) = self
            .db
            .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
            .await
        else {
            return WhatsappFlowsReadiness::Unavailable;
        };
        let Ok(migration) = self
            .db
            .collection::<Document>(MIGRATIONS)
            .find_one(doc! {"_id":"whatsapp_forms"})
            .await
        else {
            return WhatsappFlowsReadiness::Unavailable;
        };
        let Some(has_grant) = grants_cover_whatsapp_flows(&status, self.db.name()) else {
            return WhatsappFlowsReadiness::Unavailable;
        };
        if migration.is_none() && !has_grant {
            return WhatsappFlowsReadiness::Unprovisioned;
        }
        if cma_service_auth::mongodb_authority::verify_shared_schema(
            &status,
            self.db.name(),
            &role(self.db.name(), false),
        )
        .is_err()
            || migration.and_then(|doc| doc.get_i32("version").ok()) != Some(1)
        {
            return WhatsappFlowsReadiness::Unavailable;
        }
        let Ok(cursor) = self
            .db
            .collection::<Document>(WHATSAPP_FLOWS)
            .list_indexes()
            .await
        else {
            return WhatsappFlowsReadiness::Unavailable;
        };
        match cursor.try_collect::<Vec<IndexModel>>().await {
            Ok(indexes) if indexes_valid(&indexes) => WhatsappFlowsReadiness::Ready,
            _ => WhatsappFlowsReadiness::Unavailable,
        }
    }
    #[cfg(test)]
    pub(crate) async fn whatsapp_flows_ready(&self) -> Result<(), RecordError> {
        (self.whatsapp_flows_readiness().await == WhatsappFlowsReadiness::Ready)
            .then_some(())
            .ok_or_else(|| {
                RecordError::Unavailable("persistent WhatsApp Forms storage is not ready".into())
            })
    }
}
pub async fn migrate(db: &Database) -> Result<(), RecordError> {
    cma_service_migrations::marker(db, MIGRATIONS, "whatsapp_forms", "version", &[1], 1)
        .await
        .map_err(failure)?;
    // A separate optional marker preserves the base schema version and existing startup.
    let validator = doc! {"$jsonSchema":{"bsonType":"object","additionalProperties":false,"required":["_id","owner","blob","version","schema_version"],"properties":{
    "_id":{"bsonType":"string"},"owner":{"bsonType":"string","minLength":1,"maxLength":512},"blob":{"bsonType":"binData"},"version":{"bsonType":"long","minimum":1},"schema_version":{"enum":[1]},"guard_revision":{"bsonType":"long","minimum":0}}}};
    // The published schema before 1f86a1b6 omitted only the optional guard revision.
    let mut predecessor = validator.clone();
    predecessor
        .get_document_mut("$jsonSchema")
        .unwrap()
        .get_document_mut("properties")
        .unwrap()
        .remove("guard_revision");
    cma_service_migrations::collection_with_predecessors(
        db,
        WHATSAPP_FLOWS,
        validator,
        true,
        vec![predecessor],
    )
    .await
    .map_err(failure)?;
    cma_service_migrations::indexes(
        db,
        WHATSAPP_FLOWS,
        vec![IndexModel::builder().keys(doc! {"owner":1,"_id":1}).build()],
    )
    .await
    .map_err(failure)?;
    cma_service_migrations::exact_indexes(
        db,
        WHATSAPP_FLOWS,
        vec![IndexModel::builder().keys(doc! {"owner":1,"_id":1}).build()],
        indexes_valid,
    )
    .await
    .map_err(failure)?;
    cma_service_migrations::collection_with_predecessors(
        db,
        MIGRATIONS,
        super::schema::migration_validator_for(db)
            .await
            .map_err(failure)?,
        false,
        crate::records::mongo::migration_predecessors(),
    )
    .await
    .map_err(failure)?;
    cma_service_migrations::update(
        db,
        MIGRATIONS,
        doc! {"_id":"whatsapp_forms"},
        doc! {"$set":{"version":1}},
        true,
        false,
    )
    .await
    .map_err(failure)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persistent_storage_requires_exact_indexes_without_expiry_or_partial_visibility() {
        let valid = vec![
            IndexModel::builder().keys(doc! {"_id":1}).build(),
            IndexModel::builder().keys(doc! {"owner":1,"_id":1}).build(),
        ];
        assert!(indexes_valid(&valid));
        assert!(!indexes_valid(&valid[..1]));
        for options in [
            mongodb::options::IndexOptions::builder()
                .expire_after(std::time::Duration::ZERO)
                .build(),
            mongodb::options::IndexOptions::builder()
                .partial_filter_expression(doc! {"owner":"x"})
                .build(),
            mongodb::options::IndexOptions::builder()
                .sparse(true)
                .build(),
        ] {
            let mut bad = valid.clone();
            bad[1].options = Some(options);
            assert!(!indexes_valid(&bad));
        }
        let role = role("gateway", false);
        let grants = role.get_array("privileges").unwrap();
        assert_eq!(grants.len(), 1);
        assert!(!role.to_string().contains("remove"));
    }
}

#[cfg(test)]
#[path = "mongo_whatsapp_flows_tests.rs"]
mod contract_tests;
