//! Retained daily snapshots of allocated ledger projections.
use crate::allocation_bucket_publication::allocation_bucket_key;
use crate::rollup_rules::{
    checked_rollup_day, decoded_rollup_start_closed, first_rollup_source, requested_rollup_slice,
    rollup_day, rollup_evidence_field, rollup_publication, RollupSource,
};
use crate::store::usage_reports::{decode, encode, expires, unavailable};
use crate::{
    sandbox_metrics::{allocation, AllocatedPeriod, Range, Result},
    sandbox_usage::SandboxUsage,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

/// Evidence for a derived allocation projection, outside its legacy wire layout.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AllocationEvidence {
    continuity: allocation::Continuity,
    without_tail: Option<AllocatedPeriod>,
}

impl AllocationEvidence {
    // formal: no decision — Carry the optional continuity and its fallback unchanged.
    pub(crate) fn capture(projection: &allocation::Projection) -> Option<Self> {
        projection.continuity.map(|continuity| Self {
            continuity,
            without_tail: projection.without_tail.clone(),
        })
    }

    // formal: no decision — Restore the captured continuity and fallback fields.
    pub(crate) fn attach(self, projection: &mut allocation::Projection) {
        projection.continuity = Some(self.continuity);
        projection.without_tail = self.without_tail;
    }
}

pub const COLLECTION: &str = "sandbox_usage_rollups";
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rollup {
    schema_version: u32,
    sandbox_id: String,
    owner: String,
    day: u64,
    source_watermark: u64,
    range: Range,
    projection: allocation::Projection,
    #[serde(skip)]
    start_closed: bool,
}

// formal: core — Bound the actual request and admit only a retained rollup with a compatible state. | rollup_rules::checked_rollup_day
pub async fn read_rollups(
    collection: Collection<Document>,
    session: &mut ClientSession,
    states: &[SandboxUsage],
    ids: &[&str],
    range: Range,
    deadline: Duration,
) -> Result<BTreeMap<String, allocation::Projection>> {
    let day = checked_rollup_day(states.len(), range)?;
    let mut cached = BTreeMap::new();
    let mut cursor = collection
        .find(doc! {"sandbox_id":{"$in":ids},"day":day as i64})
        .max_time(deadline)
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    while let Some(d) = cursor
        .next(&mut *session)
        .await
        .transpose()
        .map_err(unavailable)?
    {
        let r = read_rollup(&d)?;
        if valid_rollup(states, range, day, &r).is_some() {
            cached.insert(r.sandbox_id, r.projection);
        }
    }
    Ok(cached)
}

// formal: core — Match the stored slice against the requested slices, then reuse only its first compatible source. | rollup_rules::requested_rollup_slice
pub fn match_cached_rollup<'a>(
    document: &Document,
    states: &'a [SandboxUsage],
    slices: &[Range],
) -> Result<Option<(Range, &'a SandboxUsage, allocation::Projection)>> {
    let rollup = read_rollup(document)?;
    let Some(slice) = requested_rollup_slice(slices, rollup.range) else {
        return Ok(None);
    };
    let state = valid_rollup(states, slice, rollup_day(slice.from), &rollup);
    Ok(state.map(|state| (slice, state, rollup.projection)))
}

// formal: core — Read supplemental BSON evidence only for the matching schema. | rollup_rules::rollup_evidence_field
fn read_rollup(document: &Document) -> Result<Rollup> {
    let mut rollup: Rollup = decode(document)?;
    if let Some(evidence) =
        rollup_evidence_field(rollup.schema_version).and_then(|field| document.get(field))
    {
        let evidence: AllocationEvidence =
            mongodb::bson::deserialize_from_bson(evidence.clone()).map_err(unavailable)?;
        evidence.attach(&mut rollup.projection);
        rollup.start_closed =
            decoded_rollup_start_closed(document.get_bool("revision_start_closed").ok());
    }
    Ok(rollup)
}

// formal: core — Pass the original decoded fields and source records to the first-compatible-source rule. | rollup_rules::first_rollup_source
fn valid_rollup<'a>(
    states: &'a [SandboxUsage],
    range: Range,
    day: u64,
    rollup: &Rollup,
) -> Option<&'a SandboxUsage> {
    first_rollup_source(
        states,
        range,
        day,
        &RollupSource {
            version: rollup.schema_version,
            sandbox_id: &rollup.sandbox_id,
            owner: &rollup.owner,
            day: rollup.day,
            watermark: rollup.source_watermark,
            interval: rollup.range,
            continuity: rollup.projection.continuity,
            tail: rollup.projection.period.projected_tail_seconds,
            start_closed: rollup.start_closed,
            complete: rollup.projection.period.complete,
        },
    )
    .map(|index| &states[index])
}

// formal: core — Project the proved day, revision and legacy-schema parameters into the retained update. | rollup_rules::rollup_publication
pub fn cache_update(
    state: &SandboxUsage,
    range: Range,
    projection: &allocation::Projection,
) -> Result<mongodb::bson::Document> {
    let plan = rollup_publication(range.from, state.last_observed_at, state.revision);
    let day = plan.day;
    let record = Rollup {
        schema_version: allocation::PROJECTION_VERSION as u32,
        sandbox_id: state.sandbox_id.to_string(),
        owner: state.owner.to_string(),
        day,
        source_watermark: state.revision,
        range,
        projection: projection.clone(),
        start_closed: plan.start_closed,
    };
    let key = allocation_bucket_key(state.sandbox_id.as_str(), day);
    let expires_at = plan.expires.unwrap_or_else(|| day + 31 * 86_400);
    let mut document = doc! {"_id":&key,"document_schema_version":1_i64,
    "sandbox_id":state.sandbox_id.as_str(),"day":day as i64,
    "expires_at":expires(expires_at),"record":encode(&record)?};
    if let Some(evidence) = AllocationEvidence::capture(projection) {
        document.insert("revision_evidence", encode(&evidence)?);
        document.insert("revision_start_closed", record.start_closed);
    }
    Ok(doc! {"q":{"_id":key},"u":[{"$replaceWith":{"$cond":[
        {"$or":[
            {"$eq":[{"$type":"$record"},"missing"]},
            {"$lt":["$record.source_watermark",plan.match_revision]},
            {"$and":[
                {"$eq":["$record.source_watermark",plan.match_revision]},
                {"$in":["$record.schema_version",plan.legacy_versions.as_slice()]},
            ]},
        ]},
        {"$literal":document},"$$ROOT",
    ]}}],"upsert":true,"multi":false})
}
