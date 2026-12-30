//! Retained daily snapshots of allocated ledger projections.
use crate::store::usage_reports::{decode, encode, expires, unavailable};
use layer2_core::{
    sandbox_metrics::{allocation, AllocatedPeriod, MetricsError, Range, Result},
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
    pub(crate) fn capture(projection: &allocation::Projection) -> Option<Self> {
        Some(Self {
            continuity: projection.continuity?,
            without_tail: projection.without_tail.clone(),
        })
    }

    pub(crate) fn attach(self, projection: &mut allocation::Projection) {
        projection.continuity = Some(self.continuity);
        projection.without_tail = self.without_tail;
    }
}

pub const COLLECTION: &str = "sandbox_usage_rollups";
const LEGACY_PROJECTION_VERSIONS: &[i32] = &[1, 2];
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

pub async fn read_rollups(
    collection: Collection<Document>,
    session: &mut ClientSession,
    states: &[SandboxUsage],
    ids: &[&str],
    range: Range,
    deadline: Duration,
) -> Result<BTreeMap<String, allocation::Projection>> {
    if states.len() > 200 || range.seconds() > 86_400 {
        return Err(MetricsError::Busy);
    }
    let day = range.from / 86_400 * 86_400;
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
        if states.iter().any(|s| valid_rollup(s, range, day, &r)) {
            cached.insert(r.sandbox_id, r.projection);
        }
    }
    Ok(cached)
}

pub fn match_cached_rollup<'a>(
    document: &Document,
    states: &'a [SandboxUsage],
    slices: &[Range],
) -> Result<Option<(Range, &'a SandboxUsage, allocation::Projection)>> {
    let rollup = read_rollup(document)?;
    let Some(slice) = slices.iter().copied().find(|slice| *slice == rollup.range) else {
        return Ok(None);
    };
    let state = states
        .iter()
        .find(|state| valid_rollup(state, slice, slice.from / 86_400 * 86_400, &rollup));
    Ok(state.map(|state| (slice, state, rollup.projection)))
}

fn read_rollup(document: &Document) -> Result<Rollup> {
    let mut rollup: Rollup = decode(document)?;
    if rollup.schema_version == allocation::PROJECTION_VERSION as u32 {
        if let Some(evidence) = document.get("revision_evidence") {
            let evidence: AllocationEvidence =
                mongodb::bson::deserialize_from_bson(evidence.clone()).map_err(unavailable)?;
            evidence.attach(&mut rollup.projection);
            rollup.start_closed = document.get_bool("revision_start_closed").unwrap_or(false);
        }
    }
    Ok(rollup)
}

fn valid_rollup(state: &SandboxUsage, range: Range, day: u64, rollup: &Rollup) -> bool {
    rollup.schema_version == allocation::PROJECTION_VERSION as u32
        && rollup.projection.continuity.is_some()
        && (rollup.projection.period.projected_tail_seconds == 0
            || state.current_allocation() == state.allocation)
        && rollup.day == day
        && rollup.range == range
        && state.sandbox_id.as_str() == rollup.sandbox_id
        && state.owner.as_str() == rollup.owner
        && (state.revision == rollup.source_watermark
            || (state.revision > rollup.source_watermark
                && (rollup.start_closed || state.created_at >= range.from)
                && rollup.projection.period.complete
                && rollup.projection.period.projected_tail_seconds == 0))
}

pub fn cache_update(
    state: &SandboxUsage,
    range: Range,
    projection: &allocation::Projection,
) -> Result<mongodb::bson::Document> {
    let day = range.from / 86_400 * 86_400;
    let record = Rollup {
        schema_version: allocation::PROJECTION_VERSION as u32,
        sandbox_id: state.sandbox_id.to_string(),
        owner: state.owner.to_string(),
        day,
        source_watermark: state.revision,
        range,
        projection: projection.clone(),
        start_closed: state.last_observed_at > range.from,
    };
    let key = format!("{}:{day}", state.sandbox_id);
    let mut document = doc! {"_id":&key,"document_schema_version":1_i64,
    "sandbox_id":state.sandbox_id.as_str(),"day":day as i64,
    "expires_at":expires(day+31*86_400),"record":encode(&record)?};
    if let Some(evidence) = AllocationEvidence::capture(projection) {
        document.insert("revision_evidence", encode(&evidence)?);
        document.insert("revision_start_closed", record.start_closed);
    }
    Ok(doc! {"q":{"_id":key},"u":[{"$replaceWith":{"$cond":[
        {"$or":[
            {"$eq":[{"$type":"$record"},"missing"]},
            {"$lt":["$record.source_watermark",state.revision as i64]},
            {"$and":[
                {"$eq":["$record.source_watermark",state.revision as i64]},
                {"$in":["$record.schema_version",LEGACY_PROJECTION_VERSIONS]},
            ]},
        ]},
        {"$literal":document},"$$ROOT",
    ]}}],"upsert":true,"multi":false})
}
