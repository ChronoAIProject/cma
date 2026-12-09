use std::collections::BTreeMap;

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};

use crate::{database_error, effects, schema, Result, IO};

use super::convergence::SANDBOXES;
use super::debts::{sandbox_shard_id, OUTBOX_DEBTS};

const AGENTS: &str = "agents";
const COMMANDS: &str = "agent_commands";
const DIRECT: &[(&str, &str)] = &[
    (SANDBOXES, "_id"),
    ("workspaces", "sandbox_id"),
    (AGENTS, "sandbox_id"),
    (OUTBOX_DEBTS, "sandbox_id"),
];
const BATCH: i64 = 128;

fn missing(collection: &str) -> Document {
    let mut filter = doc! {"shard_id": {"$exists": false}};
    match collection {
        SANDBOXES => {
            // Failed sandboxes can still enter retirement and need routing.
            filter.insert("status", doc! {"$ne": "retired"});
        }
        COMMANDS => {
            filter.insert(
                "status",
                doc! {"$in": ["queued", "in_progress", "waiting_action"]},
            );
        }
        _ => {}
    }
    filter
}

pub(super) async fn inspect(db: &Database) -> Result<()> {
    for (collection, _) in DIRECT {
        schema::absent(db, collection, missing(collection))
            .await
            .map_err(database_error)?;
    }
    schema::absent(db, COMMANDS, missing(COMMANDS))
        .await
        .map_err(database_error)
}

pub(super) async fn apply(db: &Database) -> Result<()> {
    for (collection, parent_field) in DIRECT {
        backfill(db, collection, parent_field).await?;
    }
    backfill(db, COMMANDS, "agent_id").await
}

async fn backfill(db: &Database, name: &str, parent_field: &str) -> Result<()> {
    let rows = db.collection::<Document>(name);
    let mut changed = 0;
    let mut after = None;
    loop {
        let mut filter = missing(name);
        if let Some(after) = after {
            filter.insert("_id", doc! {"$gt": after});
        }
        let mut projection = doc! {"_id": 1};
        projection.insert(parent_field, 1);
        let batch: Vec<Document> = rows
            .find(filter)
            .projection(projection)
            .sort(doc! {"_id": 1})
            .limit(BATCH)
            .max_time(IO)
            .await
            .map_err(database_error)?
            .try_collect()
            .await
            .map_err(database_error)?;
        let Some(last) = batch.last() else { break };
        after = last.get("_id").cloned();
        changed += fill_batch(db, name, parent_field, &batch).await?;
    }
    tracing::info!(collection = name, changed, "Legacy shard backfill finished");
    Ok(())
}

async fn fill_batch(
    db: &Database,
    name: &str,
    parent_field: &str,
    batch: &[Document],
) -> Result<u64> {
    let parents = batch
        .iter()
        .map(|row| string(row, parent_field))
        .collect::<Result<Vec<_>>>()?;
    let agents = if name == COMMANDS {
        let results: Vec<Document> = db
            .collection::<Document>(AGENTS)
            .find(doc! {"_id": {"$in": &parents}})
            .projection(doc! {"_id": 1, "sandbox_id": 1})
            .max_time(IO)
            .await
            .map_err(database_error)?
            .try_collect()
            .await
            .map_err(database_error)?;
        results
            .into_iter()
            .map(|row| {
                Ok((
                    string(&row, "_id")?.to_owned(),
                    string(&row, "sandbox_id")?.to_owned(),
                ))
            })
            .collect::<Result<BTreeMap<_, _>>>()?
    } else {
        BTreeMap::new()
    };
    let mut ids = Vec::with_capacity(batch.len());
    let mut branches = Vec::with_capacity(batch.len());
    for (row, parent) in batch.iter().zip(parents) {
        let id = string(row, "_id")?;
        let sandbox_id = if name == COMMANDS {
            agents
                .get(parent)
                .map(String::as_str)
                .ok_or("unsettled command has no sandbox lineage")?
        } else {
            parent
        };
        ids.push(id);
        branches.push(doc! {
            "case": {"$eq": ["$_id", {"$literal": id}]},
            "then": i32::from(sandbox_shard_id(sandbox_id)),
        });
    }
    let mut filter = missing(name);
    filter.insert("_id", doc! {"$in": ids});
    effects::fenced_transaction(db, "backfill shard IDs", async |session| {
        let result = db
            .collection::<Document>(name)
            .update_many(
                filter,
                vec![doc! {
                    "$set": {"shard_id": {"$switch": {"branches": branches}}}
                }],
            )
            .session(session)
            .await
            .map_err(database_error)?;
        Ok(result.modified_count)
    })
    .await
}

fn string<'a>(row: &'a Document, field: &str) -> Result<&'a str> {
    match row.get(field) {
        Some(Bson::String(value)) if !value.is_empty() => Ok(value),
        _ => Err("invalid legacy shard identity"),
    }
}
