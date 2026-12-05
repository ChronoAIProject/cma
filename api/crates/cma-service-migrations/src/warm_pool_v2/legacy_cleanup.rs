//! Idempotent convergence cleanup for non-terminal legacy `warm_sandboxes` residue.

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};

use super::schema::LEGACY_WARM_SANDBOXES;
use crate::{database_error, effects, schema, Result, IO};

const NON_TERMINAL_STATES: [&str; 4] = ["preparing", "installing", "ready", "retiring"];
const RETIRED: &str = "retired";
const RETIREMENT_SETTLED_FIELD: &str = "retirement_settled";
const RETIREMENT_SETTLED_VERSION: i32 = 1;
const BATCH: i64 = 128;

fn residue_filter() -> Document {
    doc! {
        "$or": [
            {"state": {"$in": NON_TERMINAL_STATES}},
            {"record.state": {"$in": NON_TERMINAL_STATES}},
        ],
    }
}

pub(super) async fn inspect(db: &Database) -> Result<()> {
    schema::absent(db, LEGACY_WARM_SANDBOXES, residue_filter())
        .await
        .map_err(database_error)
}

pub(super) async fn apply(db: &Database) -> Result<()> {
    let rows = db.collection::<Document>(LEGACY_WARM_SANDBOXES);
    let mut converged = 0_u64;
    let mut after: Option<Bson> = None;

    loop {
        let mut filter = residue_filter();
        if let Some(cursor_id) = &after {
            filter.insert("_id", doc! {"$gt": cursor_id.clone()});
        }
        let batch: Vec<Document> = rows
            .find(filter)
            .projection(doc! {"_id": 1})
            .sort(doc! {"_id": 1})
            .limit(BATCH)
            .max_time(IO)
            .await
            .map_err(database_error)?
            .try_collect()
            .await
            .map_err(database_error)?;
        let Some(last) = batch.last() else {
            break;
        };
        after = last.get("_id").cloned();

        for row in batch {
            let id = row
                .get("_id")
                .cloned()
                .ok_or("legacy warm sandbox residue missing _id")?;
            let changed = effects::fenced_transaction(
                db,
                "converge legacy warm_sandboxes residue",
                async |session| converge_one(db, session, &id).await,
            )
            .await?;
            converged += u64::from(changed);
        }
    }

    tracing::info!(
        converged,
        "Legacy warm_sandboxes residue convergence finished"
    );
    Ok(())
}

async fn converge_one(db: &Database, session: &mut ClientSession, id: &Bson) -> Result<bool> {
    let rows = db.collection::<Document>(LEGACY_WARM_SANDBOXES);
    let mut filter = residue_filter();
    filter.insert("_id", id.clone());
    let Some(row) = rows
        .find_one(filter.clone())
        .session(&mut *session)
        .await
        .map_err(database_error)?
    else {
        return Ok(false);
    };

    if has_unreleased_allocation(&row)? {
        return Err("legacy warm sandbox residue holds unreleased runtime or home");
    }

    let now = DateTime::now();
    let seconds = now.timestamp_millis().div_euclid(1_000);
    let stamp = DateTime::from_millis(seconds * 1_000)
        .try_to_rfc3339_string()
        .map_err(|_| "invalid legacy warm sandbox convergence timestamp")?;

    let mut set = doc! {
        "state": RETIRED,
        RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
        "updated_at": &stamp,
    };
    let mut unset = doc! {
        "check_after": "",
        "lease_until": "",
        "lease_holder": "",
    };

    if let Some(revision) = optional_int(&row, "revision")? {
        let next = revision
            .checked_add(1)
            .ok_or("legacy warm sandbox revision overflow")?;
        set.insert("revision", next);
        filter.insert(
            "revision",
            row.get("revision").cloned().unwrap_or(Bson::Null),
        );
    }

    if let Some(record) = row.get("record").and_then(Bson::as_document) {
        set.insert("record.state", RETIRED);
        set.insert("record.updated_at", &stamp);
        unset.insert("record.lease", "");
        if let Some(record_revision) = optional_int(record, "revision")? {
            let next = record_revision
                .checked_add(1)
                .ok_or("legacy warm sandbox record revision overflow")?;
            set.insert("record.revision", next);
        }
    }

    let result = rows
        .update_one(filter, doc! {"$set": set, "$unset": unset})
        .session(session)
        .await
        .map_err(database_error)?;
    if result.modified_count != 1 {
        return Err("legacy warm sandbox residue changed during convergence");
    }
    Ok(true)
}

fn has_unreleased_allocation(row: &Document) -> Result<bool> {
    let Some(record) = row.get("record").and_then(Bson::as_document) else {
        return Ok(false);
    };
    if matches!(record.get("runtime"), Some(Bson::Document(_))) {
        return Ok(true);
    }
    if let Some(home) = record.get("home").and_then(Bson::as_document) {
        let released = home.get_bool("released").unwrap_or(false);
        let has_evidence = matches!(home.get("receipt"), Some(Bson::Document(_)))
            || matches!(home.get("request"), Some(Bson::Document(_)));
        if has_evidence && !released {
            return Ok(true);
        }
    }
    Ok(false)
}

fn optional_int(doc: &Document, field: &str) -> Result<Option<i64>> {
    match doc.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Int32(value)) => Ok(Some(i64::from(*value))),
        Some(Bson::Int64(value)) => Ok(Some(*value)),
        _ => Err("invalid legacy warm sandbox integer field"),
    }
}
