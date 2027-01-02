use crate::{
    completeness_contract::Basis,
    completeness_outcomes::{outcome_write, Outcome, RetryWrite, StoredAttempt},
    retry_keys::{decoded_minute, retry_due_at, retry_stem_end, signed_minute},
};
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession, Collection,
};

pub enum OutcomeStoreError {
    Corrupt,
    Driver(mongodb::error::Error),
}

// formal: no decision — Interpolate the existing digest and stream into the original key prefix.
fn prefix(namespace_digest: &str, stream: &str) -> String {
    format!("{namespace_digest}/{stream}/")
}

// formal: no decision — Encode the original minute and basis as the same BSON identifier.
fn outcome_key(namespace_digest: &str, stream: &str, minute: u64, basis: Basis) -> Document {
    doc! {"usage_completeness_outcome_v1":format!("{}{minute:016x}/{basis:?}",prefix(namespace_digest,stream))}
}

// formal: no decision — Encode the original retry ID with the same BSON field and minute format.
fn retry_key(namespace_digest: &str, stream: &str, minute: u64) -> Document {
    doc! {"usage_completeness_retry_v1":format!("{}{minute:016x}",prefix(namespace_digest,stream))}
}

// formal: core — The MongoDB writes and clock implement the proved outcome plan and due timestamp. | completeness_outcomes::outcome_write | retry_keys::signed_minute | retry_keys::retry_due_at
pub async fn record_outcome(
    rows: Collection<Document>,
    session: &mut ClientSession,
    namespace_digest: &str,
    source: &str,
    minute: u64,
    basis: Basis,
    outcome: Outcome<'_>,
) -> Result<(), OutcomeStoreError> {
    use OutcomeStoreError::{Corrupt, Driver};
    let id = outcome_key(namespace_digest, source, minute, basis);
    let previous = rows
        .find_one(doc! {"_id": &id})
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    let previous = match previous {
        Some(row) => StoredAttempt::Row(row.get_i64("attempts").ok()),
        None => StoredAttempt::NoRow,
    };
    let plan = outcome_write(previous, basis, outcome).ok_or(Corrupt)?;
    let stored_minute = signed_minute(minute).ok_or(Corrupt)?;
    rows.replace_one(
        doc! {"_id": &id},
        doc! {"_id": id, "document_schema_version": 1_i64, "status": plan.status,
        "reason": plan.reason, "attempts": plan.attempts, "minute": stored_minute,
        "updated_at": DateTime::now()},
    )
    .upsert(plan.upsert)
    .session(&mut *session)
    .await
    .map_err(Driver)?;
    match plan.retry {
        RetryWrite::Leave => {}
        RetryWrite::Schedule { delay_seconds } => {
            let id = retry_key(namespace_digest, source, minute);
            let (due, overflow) = retry_due_at(DateTime::now().timestamp_millis(), delay_seconds);
            debug_assert!(!overflow, "attempt to add with overflow");
            rows.update_one(
                doc! {"_id": &id},
                doc! {"$set": {"document_schema_version": 1_i64, "minute": stored_minute,
                "due_at": DateTime::from_millis(due)}},
            )
            .upsert(true)
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        }
        RetryWrite::Delete => {
            let id = retry_key(namespace_digest, source, minute);
            rows.delete_one(doc! {"_id": id})
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        }
    }
    Ok(())
}

// formal: core — MongoDB selects the first due retry in the proved prefix and decodes its minute. | retry_keys::retry_stem_end | retry_keys::decoded_minute
pub async fn due_allocated_retry(
    rows: Collection<Document>,
    session: &mut ClientSession,
    namespace_digest: &str,
    source: &str,
) -> Result<Option<u64>, OutcomeStoreError> {
    use OutcomeStoreError::{Corrupt, Driver};
    let prefix = prefix(namespace_digest, source);
    let end = retry_stem_end(prefix.as_bytes());
    let upper = format!("{}0", &prefix[..end]);
    let row = rows
        .find_one(
            doc! {"_id": {"$gte": {"usage_completeness_retry_v1": prefix},
            "$lt": {"usage_completeness_retry_v1": upper}}, "due_at": {"$lte": DateTime::now()}},
        )
        .sort(doc! {"_id": 1})
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    row.map(|row| decoded_minute(row.get_i64("minute").ok()).ok_or(Corrupt))
        .transpose()
}
