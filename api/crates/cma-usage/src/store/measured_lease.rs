use crate::measured_lease_rules::{
    measured_claim_plan, measured_lease_clock, measured_lease_fenced, measured_lease_scope,
    measured_lease_seconds, ClaimHolder,
};
use crate::store::{
    measured_export_keys as keys,
    measured_export_records::{MeasuredLease, MeasuredRecordError, MeasuredStream},
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::ReturnDocument,
    ClientSession, Collection, Database,
};

pub enum MeasuredClaimError {
    Record(MeasuredRecordError),
    Unavailable,
    Corrupt,
}

pub enum MeasuredFenceError {
    Driver(mongodb::error::Error),
    Conflict,
}

// formal: core — Project the actual MongoDB server time through the signed timestamp rule. | measured_lease_rules::measured_lease_seconds
pub async fn server_now(database: &Database) -> Option<u64> {
    let reply = database.run_command(doc! {"hello":1}).await.ok()?;
    let millis = reply.get_datetime("localTime").ok()?.timestamp_millis();
    measured_lease_seconds(millis)
}

// formal: core — Encode the exact incumbent identity and the verified strict server-clock comparison. | measured_lease_rules::measured_lease_clock
pub fn active_filter(lease: &MeasuredLease) -> Document {
    doc! {
        "_id":keys::id(&lease.stream.key()),
        "lease_holder":&lease.holder,
        "lease_generation":lease.generation,
        "$expr":{"$and":lease_predicates(false)},
    }
}

// formal: core — Carry the scalar BSON checks and the admitted deadline comparison in their original order. | measured_lease_rules::measured_lease_clock
fn lease_predicates(claim: bool) -> Vec<Document> {
    vec![
        doc! {"$eq":[{"$type":"$lease_holder"},"string"]},
        doc! {"$in":[{"$type":"$lease_generation"},["int","long"]]},
        doc! {"$eq":[{"$type":"$lease_until"},"date"]},
        doc! {(measured_lease_clock(claim)):["$lease_until","$$NOW"]},
    ]
}

// formal: core — Check the exact namespace, then apply the verified holder and generation plan using the server clock.
// | measured_lease_rules::measured_lease_scope | measured_lease_rules::measured_claim_plan | measured_lease_rules::measured_lease_clock | measured_lease_rules::measured_lease_seconds
pub async fn claim_measured(
    inventory: &Collection<Document>,
    namespace: &str,
    key: &str,
    member: Option<&str>,
) -> Result<Option<MeasuredLease>, MeasuredClaimError> {
    if !measured_lease_scope(key, &keys::prefix("stream", namespace)) {
        return Err(MeasuredClaimError::Corrupt);
    }
    let (filter, write) = claim_write(key, member);
    let row = inventory
        .find_one_and_update(filter, write)
        .return_document(ReturnDocument::After)
        .await
        .map_err(|_| MeasuredClaimError::Unavailable)?;
    row.map(|row| {
        Ok(MeasuredLease {
            stream: MeasuredStream::read(&row).map_err(MeasuredClaimError::Record)?,
            holder: row.get_str("lease_holder").map_err(|_| MeasuredClaimError::Unavailable)?.into(),
            generation: row.get_i64("lease_generation").map_err(|_| MeasuredClaimError::Unavailable)?,
            now: measured_lease_seconds(row.get_datetime("lease_started_at")
                .map_err(|_| MeasuredClaimError::Unavailable)?.timestamp_millis())
                .ok_or(MeasuredClaimError::Unavailable)?,
        })
    })
    .transpose()
}

// formal: core — BSON carries the verified generation interval, holder spelling, next generation and duration. | measured_lease_rules::measured_claim_plan | measured_lease_rules::measured_lease_clock
fn claim_write(key: &str, member: Option<&str>) -> (Document, Vec<Document>) {
    let plan = measured_claim_plan(member);
    let next = doc! {"$add":["$lease_generation",plan.generation_step]};
    let holder = match plan.holder {
        ClaimHolder::Member(member) => doc! {"$literal":member},
        ClaimHolder::NextGeneration => doc! {"$toString":&next},
    };
    (
        doc! {"_id":keys::id(key),"lease_generation":{"$gte":plan.generation_min,"$lt":plan.generation_end},
            "$expr":{"$and":lease_predicates(true)}},
        vec![doc! {"$set":{"lease_holder":holder,"lease_generation":next,
            "lease_started_at":"$$NOW","lease_until":{"$add":["$$NOW",plan.duration_ms]}}}],
    )
}

// formal: core — Apply the original epoch release write to the verified active lease filter. | measured_lease_rules::measured_lease_clock
pub async fn release_measured(inventory: &Collection<Document>, lease: &MeasuredLease) -> mongodb::error::Result<()> {
    inventory
        .update_one(active_filter(lease), release_write())
        .await?;
    Ok(())
}

// formal: no decision — Encode the fixed epoch deadline used to release the current lease.
fn release_write() -> Document {
    doc! {"$set":{"lease_until":DateTime::from_millis(0)}}
}

// formal: core — Compare the exact incumbent and encoded record under the caller transaction, then check the actual MongoDB match count.
// | measured_lease_rules::measured_lease_clock | measured_lease_rules::measured_lease_fenced
pub async fn fence_measured(
    inventory: &Collection<Document>,
    session: &mut ClientSession,
    lease: &MeasuredLease,
    record: Bson,
) -> Result<(), MeasuredFenceError> {
    let (filter, write) = fence_write(lease, record);
    let changed = inventory
        .update_one(filter, write)
        .session(session)
        .await
        .map_err(MeasuredFenceError::Driver)?;
    if !measured_lease_fenced(changed.matched_count) {
        return Err(MeasuredFenceError::Conflict);
    }
    Ok(())
}

// formal: core — Encode the original retained record under the exact incumbent filter. | measured_lease_rules::measured_lease_clock
fn fence_write(lease: &MeasuredLease, record: Bson) -> (Document, Document) {
    let mut filter = active_filter(lease);
    filter.insert("record", record);
    (filter, doc! {"$inc":{"publication_fence":1_i64}})
}

#[cfg(test)]
#[path = "measured_lease_tests.rs"]
mod tests;
