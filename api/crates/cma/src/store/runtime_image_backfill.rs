//! Explicit migration of settled image evidence in bounded pages.

use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::TryStreamExt;
use layer2_core::sandbox::runtime_image_authority::{
    LegacyRuntimeImageReason, RuntimeImageAuthoritySource, RuntimeImageResolution,
};
use mongodb::bson::{doc, Document};
use mongodb::options::{DatabaseOptions, ReadConcern};
use mongodb::{Client, ClientSession, Database};
use serde_json::{json, Value};

use super::{
    sandbox_mongo::{commit_transaction, record_bson, signed, start_transaction, CommitOutcome},
    sandbox_usage,
    sandboxes::read_sandbox,
    transaction_terminal::GuardedTerminal as _,
    work_schema,
};

const SANDBOXES: &str = "sandboxes";
const PAGE_SIZE: usize = 50;
const UNAVAILABLE: &str = "runtime image backfill is unavailable";
type Result<T> = std::result::Result<T, &'static str>;

pub(super) async fn command(args: &[String]) -> Result<Value> {
    match args {
        [] => dry_run(&open_database().await?, "").await,
        [mode, after] if mode == "--after" && valid_cursor(after) => {
            dry_run(&open_database().await?, after).await
        }
        [mode, id, revision] if mode == "--apply" && valid_cursor(id) => {
            let revision = revision
                .parse::<u64>()
                .ok()
                .filter(|r| *r > 0)
                .ok_or("expected a positive Sandbox revision")?;
            if std::env::var("CHRONO_RUNTIME_IMAGE_AUTHORITY_ENABLED").as_deref() != Ok("true") {
                return Err("runtime image authority writes are disabled");
            }
            let outcome = apply(&open_database().await?, id, revision).await?;
            tracing::info!(outcome, "Runtime image backfill evaluated");
            Ok(json!({"outcome": outcome}))
        }
        _ => Err("usage: --runtime-image-backfill [--after SANDBOX | --apply SANDBOX REVISION]"),
    }
}

fn valid_cursor(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

async fn open_database() -> Result<Database> {
    let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| UNAVAILABLE)?;
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| UNAVAILABLE)?;
    let client = Client::with_uri_str(uri).await.map_err(|_| UNAVAILABLE)?;
    Ok(client.database_with_options(
        &name,
        DatabaseOptions::builder()
            .read_concern(ReadConcern::majority())
            .build(),
    ))
}

async fn dry_run(database: &Database, after: &str) -> Result<Value> {
    let mut rows = database
        .collection::<Document>(SANDBOXES)
        .find(doc! {"_id": {"$gt": after}})
        .sort(doc! {"_id": 1})
        .limit((PAGE_SIZE + 1) as i64)
        .max_time(Duration::from_secs(5))
        .await
        .map_err(|_| UNAVAILABLE)?;
    let mut counts = BTreeMap::new();
    let mut last = None;
    for _ in 0..PAGE_SIZE {
        let Some(row) = rows.try_next().await.map_err(|_| UNAVAILABLE)? else {
            break;
        };
        last = Some(
            row.get_str("_id")
                .map_err(|_| "invalid Sandbox identity")?
                .to_owned(),
        );
        let reason = match read_sandbox(&row) {
            Ok(sandbox) => match sandbox.resolve_runtime_image() {
                RuntimeImageResolution::Pinned(_) => "already_pinned",
                RuntimeImageResolution::LegacyVerified(_) => "verified",
                RuntimeImageResolution::Unverifiable(reason) => reason_code(reason),
            },
            Err(_) => "unreadable_record",
        };
        *counts.entry(reason).or_insert(0_usize) += 1;
    }
    let next = if rows.try_next().await.map_err(|_| UNAVAILABLE)?.is_some() {
        last
    } else {
        None
    };
    Ok(json!({"counts": counts, "next": next}))
}

pub(super) async fn apply(database: &Database, id: &str, expected: u64) -> Result<&'static str> {
    let mut session = database
        .client()
        .start_session()
        .await
        .map_err(|_| UNAVAILABLE)?;
    start_transaction(&mut session)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let proposed = match apply_in_transaction(database, id, expected, &mut session).await {
        Ok("recorded") => "recorded",
        outcome => {
            session.abort_guarded().await.map_err(|_| UNAVAILABLE)?;
            return outcome;
        }
    };
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(proposed),
        CommitOutcome::Retry(_) => {
            Err("backfill conflicted. Read the current revision before retrying")
        }
        CommitOutcome::Unknown(_) => {
            let row = database
                .collection::<Document>(SANDBOXES)
                .find_one(doc! {"_id": id})
                .read_concern(ReadConcern::majority())
                .max_time(Duration::from_secs(5))
                .await
                .map_err(|_| UNAVAILABLE)?;
            if row
                .as_ref()
                .and_then(|row| read_sandbox(row).ok())
                .and_then(|sandbox| sandbox.runtime_image_authority().map(|pin| pin.source()))
                .is_some_and(|source| replay(source, expected))
            {
                Ok("already_recorded")
            } else {
                Err("backfill commit is unresolved. Read the current revision before retrying")
            }
        }
        CommitOutcome::Failed(_) => Err(UNAVAILABLE),
    }
}

async fn apply_in_transaction(
    database: &Database,
    id: &str,
    expected: u64,
    session: &mut ClientSession,
) -> Result<&'static str> {
    let sandboxes = database.collection::<Document>(SANDBOXES);
    let row = sandboxes
        .find_one(doc! {"_id": id})
        .session(&mut *session)
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or("Sandbox does not exist")?;
    let mut sandbox = read_sandbox(&row).map_err(|_| "Sandbox record is unreadable")?;
    if let Some(pin) = sandbox.runtime_image_authority() {
        return if replay(pin.source(), expected) {
            Ok("already_recorded")
        } else {
            Err("Sandbox already has runtime image authority")
        };
    }
    if sandbox.revision != expected {
        return Err("Sandbox revision changed");
    }
    if let RuntimeImageResolution::Unverifiable(reason) = sandbox.resolve_runtime_image() {
        return Ok(reason_code(reason));
    }
    sandbox
        .backfill_runtime_image_authority()
        .map_err(|_| "image evidence could not be retained")?;
    let pin = sandbox.runtime_image_authority().ok_or(UNAVAILABLE)?;
    let new_revision = signed(sandbox.revision, "Sandbox revision").map_err(|_| UNAVAILABLE)?;
    let previous = signed(expected, "Sandbox revision").map_err(|_| UNAVAILABLE)?;
    work_schema::floor::retain_runtime_image_authority(database, session)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let updated = sandboxes.update_one(
        doc! {"_id": id, "revision": previous, "record.revision": previous,
            "document_schema_version": row.get("document_schema_version").ok_or(UNAVAILABLE)?.clone(),
            "record.lifecycle.runtime_image_authority": {"$exists": false}},
        doc! {"$set": {
            "document_schema_version": work_schema::RUNTIME_IMAGE_AUTHORITY_VERSION,
            "revision": new_revision, "record.revision": new_revision,
            "record.lifecycle.runtime_image_authority": record_bson(pin).map_err(|_| UNAVAILABLE)?,
        }},
    ).session(&mut *session).await.map_err(|_| UNAVAILABLE)?;
    if updated.matched_count != 1 {
        return Err("Sandbox revision changed");
    }
    // This metadata-only change contributes no allocation edge. A previously
    // lagging watermark must remain visible to the existing rebaseline logic.
    database.collection::<Document>(sandbox_usage::STATES).update_one(
        doc! {"_id": id, "owner": sandbox.owner.as_str(),
            "record.source_revision": previous, "record.source_seq": row.get_i64("last_seq").map_err(|_| UNAVAILABLE)?},
        doc! {"$set": {"record.source_revision": new_revision}},
    ).session(session).await.map_err(|_| UNAVAILABLE)?;
    Ok("recorded")
}

fn replay(source: RuntimeImageAuthoritySource, expected: u64) -> bool {
    matches!(source, RuntimeImageAuthoritySource::LegacyVerification { revision } if revision.checked_sub(1) == Some(expected))
}

fn reason_code(reason: LegacyRuntimeImageReason) -> &'static str {
    match reason {
        LegacyRuntimeImageReason::MissingEvidence => "missing_evidence",
        LegacyRuntimeImageReason::InvalidEvidence => "invalid_evidence",
        LegacyRuntimeImageReason::ConflictingEvidence => "conflicting_evidence",
        LegacyRuntimeImageReason::UnsettledEffect => "unsettled_effect",
    }
}
