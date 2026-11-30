//! Indexed witnesses for retained schema floors and legacy databases.

use std::time::Duration;

use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    Database,
};
use sha2::{Digest, Sha256};

use crate::store::migrations::index_inventory;

pub(in crate::store) const MIGRATION: &str = "am-startup-floor-indexes-v1";
pub(in crate::store) const COLLECTIONS: [&str; 4] =
    ["agents", "sandboxes", "workspaces", "sandbox_credentials"];
const VERSION_FIELD: &str = "document_schema_version";
pub(in crate::store) const TIMEOUT_FIELD: &str = "record.conversation.turn_timeout";
const LEGACY_LIMIT: i32 = 32;
const IO: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(in crate::store) enum Index {
    Versions,
    TurnTimeout,
}

fn definition(collection: &str, index: Index) -> Document {
    match index {
        Index::Versions => {
            let versions: &[i64] = match collection {
                "agents" => &[2],
                "sandboxes" => &[3, 5, 6, 7],
                "workspaces" => &[3],
                "sandbox_credentials" => &[3, 5],
                _ => unreachable!("only retained floor collections have a version index"),
            };
            doc! {
                "name": "am_startup_floor_versions_v1",
                "key": {VERSION_FIELD: 1, "_id": 1},
                "partialFilterExpression": {VERSION_FIELD: {"$in": versions.to_vec()}},
            }
        }
        Index::TurnTimeout => doc! {
            "name": "am_startup_floor_turn_timeout_v1",
            "key": {TIMEOUT_FIELD: 1},
            "sparse": true,
        },
    }
}

fn unavailable(collection: &str) -> StoreError {
    StoreError::Unavailable(format!(
        "startup floor witness unavailable for {collection}"
    ))
}

pub(in crate::store) async fn any(
    database: &Database,
    collection: &str,
    filter: Document,
    index: Index,
) -> Result<bool, StoreError> {
    let expected = definition(collection, index);
    // A hint against a drifted partial index can silently omit matching rows.
    // Qualify its exact definition before relying on either presence or absence.
    let Some(missing) = index_inventory::strict_pending_if_present(database, collection, &expected)
        .await
        .map_err(|_| unavailable(collection))?
    else {
        return Ok(false);
    };
    if !missing.is_empty() {
        return bounded_legacy(database, collection, filter).await;
    }
    let name = expected.get_str("name").expect("static floor index name");
    database
        .collection::<Document>(collection)
        .find_one(filter)
        .hint(Hint::Name(name.into()))
        .projection(doc! {"_id": 1})
        .max_time(IO)
        .await
        .map(|row| row.is_some())
        .map_err(|_| unavailable(collection))
}

async fn bounded_legacy(
    database: &Database,
    collection: &str,
    filter: Document,
) -> Result<bool, StoreError> {
    // Limit the primary-key traversal before applying the legacy predicate.
    // The same command proves that an empty result covers the entire fixture.
    let result = database
        .run_command(doc! {
            "aggregate": collection,
            "pipeline": [
                {"$sort": {"_id": 1}},
                {"$limit": LEGACY_LIMIT + 1},
                {"$facet": {
                    "checked": [{"$count": "count"}],
                    "matches": [{"$match": filter}, {"$limit": 1}, {"$project": {"_id": 1}}],
                }},
            ],
            "hint": "_id_",
            "cursor": {"batchSize": 2},
            "allowDiskUse": false,
            "maxTimeMS": 2000,
        })
        .await
        .map_err(|_| unavailable(collection))?;
    let batch = index_inventory::entries(&result).map_err(|_| unavailable(collection))?;
    let [result] = batch.as_slice() else {
        return Err(unavailable(collection));
    };
    let matches = result
        .get_array("matches")
        .map_err(|_| unavailable(collection))?;
    if !matches.is_empty() {
        return Ok(true);
    }
    let checked = result
        .get_array("checked")
        .map_err(|_| unavailable(collection))?;
    match checked.as_slice() {
        [] => Ok(false),
        [count]
            if count
                .as_document()
                .and_then(|row| row.get_i32("count").ok())
                .is_some_and(|count| (1..=LEGACY_LIMIT).contains(&count)) =>
        {
            Ok(false)
        }
        _ => Err(StoreError::Unavailable(format!(
            "run migration {MIGRATION} to verify the startup floor for {collection}"
        ))),
    }
}

fn definitions() -> impl Iterator<Item = (&'static str, Document)> {
    COLLECTIONS
        .into_iter()
        .map(|name| (name, definition(name, Index::Versions)))
        .chain([("agents", definition("agents", Index::TurnTimeout))])
}

pub(in crate::store) fn checksum() -> String {
    let mut digest = Sha256::new();
    digest.update(MIGRATION);
    for (collection, definition) in definitions() {
        digest.update(collection);
        digest.update(serde_json::to_vec(&definition).expect("static floor index definition"));
    }
    format!("{:x}", digest.finalize())
}

pub(in crate::store) async fn inspect(
    database: &Database,
) -> Result<Vec<(&'static str, Document)>, &'static str> {
    let mut pending = Vec::new();
    for (collection, definition) in definitions() {
        let missing = index_inventory::strict_pending_if_present(database, collection, &definition)
            .await?
            .unwrap_or_else(|| vec![definition]);
        pending.extend(
            missing
                .into_iter()
                .map(|definition| (collection, definition)),
        );
    }
    Ok(pending)
}

#[cfg(test)]
pub(in crate::store) async fn prepare_test_database(database: &Database) {
    for (collection, definition) in inspect(database).await.expect("inspect test startup floor") {
        create(database, collection, definition)
            .await
            .expect("install test startup floor");
    }
}

pub(in crate::store) async fn create(
    database: &Database,
    collection: &str,
    requested: Document,
) -> Result<bool, &'static str> {
    let (_, definition) = definitions()
        .find(|(name, definition)| *name == collection && definition == &requested)
        .ok_or("unreviewed startup floor index request")?;
    if index_inventory::strict_pending_if_present(database, collection, &definition)
        .await?
        .is_some_and(|missing| missing.is_empty())
    {
        return Ok(false);
    }
    let response = database
        .run_command(doc! {
            "createIndexes": collection,
            "indexes": [definition],
            "maxTimeMS": 30000,
            "writeConcern": {"w": "majority", "wtimeout": 5000},
        })
        .await
        .map_err(|_| "startup floor index outcome uncertain; inspect before retry")?;
    if response.contains_key("writeConcernError") {
        return Err("startup floor index acknowledgement uncertain");
    }
    let count = |key| {
        response
            .get_i64(key)
            .or_else(|_| response.get_i32(key).map(i64::from))
            .map_err(|_| "startup floor index count malformed")
    };
    let before = count("numIndexesBefore")?;
    let after = count("numIndexesAfter")?;
    if before < 0
        || before
            .checked_add(1)
            .is_none_or(|limit| !(before..=limit).contains(&after))
    {
        return Err("startup floor index count inconsistent");
    }
    Ok(after > before)
}
