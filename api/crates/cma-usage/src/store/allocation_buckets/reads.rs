//! Bounded BSON reads for complete days and partial-day projections.
use super::*;
use crate::allocation_bucket_publication::{
    admit_bucket_read, append_page_bytes, bucket_cursor_plan, confirm_bucket_insert,
    plan_bucket_dates, validate_page_row, BucketCursorKind, BucketReadAdmission,
};
use mongodb::{ClientSession, Collection};
use std::{collections::BTreeMap, time::Duration};

const SANDBOXES_PER_CURSOR: usize = 32;
const DAYS_PER_SANDBOX: usize = 31;

// formal: core — Apply the proved page and cursor decisions to the original session reads. | allocation_bucket_publication::validate_page_row
pub async fn read_bucket_page(
    collection: Collection<Document>,
    session: &mut ClientSession,
    states: &[SandboxUsage],
    range: Range,
    deadline: Duration,
) -> Result<BTreeMap<(String, u64), DayBucket>> {
    match admit_bucket_read(states.len(), range) {
        BucketReadAdmission::Busy => return Err(MetricsError::Busy),
        BucketReadAdmission::Empty => return Ok(BTreeMap::new()),
        BucketReadAdmission::Query => (),
    }
    let mut ids: Vec<_> = states
        .iter()
        .map(|state| state.sandbox_id.as_str())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let date_plan = plan_bucket_dates(range);
    let edges: Vec<_> = [date_plan.first_partial, date_plan.last_partial]
        .into_iter()
        .flatten()
        .map(|day| day as i64)
        .collect();
    let mut out = BTreeMap::new();
    let mut bytes = 0;
    // Fetch each document once. Only the at-most-two partial dates carry
    // original projection inputs; interior history transfers daily totals.
    for pass in bucket_cursor_plan(&date_plan) {
        let boundary = matches!(pass, BucketCursorKind::Partial);
        let dates = if boundary {
            doc! {"$in":&edges}
        } else {
            doc! {"$gte":date_plan.first_seen_day as i64,"$lt":date_plan.end_exclusive as i64,"$nin":&edges}
        };
        let mut projection = doc! {"record":0,"content_sha256":0};
        if !boundary {
            projection.extend(doc! {"boundary_record":0,"boundary_sha256":0});
        }
        // A dense month can consume one cursor's server budget over several
        // batches. Bound each cursor while using the caller's same snapshot.
        for group in ids.chunks(SANDBOXES_PER_CURSOR) {
            let mut cursor = collection
                .find(doc! {
                    "sandbox_id":{"$in":group},"day":dates.clone(),
                    "projection_version": allocation::PROJECTION_VERSION,
                })
                .projection(projection.clone())
                .batch_size((group.len() * DAYS_PER_SANDBOX) as u32)
                .max_time(deadline)
                .session(&mut *session)
                .await
                .map_err(unavailable)?;
            while let Some(document) = cursor
                .next(&mut *session)
                .await
                .transpose()
                .map_err(unavailable)?
            {
                bytes = append_page_bytes(
                    bytes,
                    mongodb::bson::serialize_to_vec(&document)
                        .map_err(unavailable)?
                        .len(),
                )?;
                let bucket = if boundary {
                    DayBucket::read_boundary(&document)?
                } else {
                    DayBucket::read_summary(&document)?
                };
                validate_page_row(
                    group,
                    &bucket.sandbox_id,
                    range,
                    bucket.day,
                    out.len(),
                    &ids,
                )?;
                let prior = out.insert((bucket.sandbox_id.clone(), bucket.day), bucket);
                confirm_bucket_insert(prior.is_some())?;
            }
        }
    }
    Ok(out)
}
