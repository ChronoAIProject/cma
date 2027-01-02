//! Read a complete v1 custody snapshot before pairing physical samples.
use super::{model::ReadObservation, CaptureError};
use crate::measured_index_model_rules::measured_index_source_kind;
use crate::measured_preview_rules::{
    measured_preview_conflict, measured_preview_disputed, measured_preview_fetch,
    measured_preview_select_series, measured_preview_interval, measured_preview_retain,
    measured_preview_scan, measured_preview_status, measured_preview_window, PreviewInterval,
    RetainedSampleWrite,
};
use crate::sandbox_metrics::{
    measured_evidence::{
        interval::{normalize_series, CustodySample, MeasuredInterval},
        RetainedObservation,
    },
    Range,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{Hint, ReadConcern},
    Client, ClientSession, Collection,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

pub const MAX_ROWS: usize = 16_384;
const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct Position {
    sample: Option<RetainedObservation>,
    conflicts: Vec<RetainedObservation>,
}

pub type Positions = BTreeMap<String, Position>;

pub struct PreviewStore<'a> {
    pub client: &'a Client,
    pub rows: &'a Collection<Document>,
    pub decode: ReadObservation,
}

impl PreviewStore<'_> {
    // formal: core — Use the original checked milliseconds, snapshot read and interval-coverage status. | measured_preview_rules::measured_preview_window
    pub async fn preview_bounded(
        &self,
        anchor: &str,
        window: Range,
        row_limit: usize,
        indexed: Option<
            impl AsyncFnOnce(&str, u64, u64, &mut ClientSession) -> Result<Positions, CaptureError>,
        >,
    ) -> Result<Value, CaptureError> {
        let (from_ms, to_ms) =
            measured_preview_window(window.from, window.to).ok_or(CaptureError::Unavailable)?;
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let positions = match indexed {
            Some(read) => read(anchor, from_ms, to_ms, &mut session).await?,
            None => self.read_positions(&mut session, row_limit).await?,
        };
        let snapshot = session.snapshot_time().ok_or(CaptureError::Unavailable)?;
        let intervals = normalize(&positions, anchor, from_ms..to_ms)?;
        Ok(json!({
            "snapshot": {"seconds": snapshot.time, "increment": snapshot.increment},
            "from_ms": from_ms,
            "to_ms": to_ms,
            "intervals": intervals.iter().map(encode_interval).collect::<Vec<_>>(),
            "status": measured_preview_status(intervals.len()),
        }))
    }
    // formal: core — Keep the original snapshot cursor and the precise count and byte limits. | measured_preview_rules::measured_preview_scan
    pub async fn read_positions(
        &self,
        session: &mut ClientSession,
        row_limit: usize,
    ) -> Result<Positions, CaptureError> {
        let mut cursor = self
            .rows
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .hint(Hint::Name("_id_".into()))
            .limit(measured_preview_fetch(row_limit as i64))
            .batch_size(64)
            .max_time(Duration::from_secs(15))
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let mut stream = cursor.stream(&mut *session);
        let mut positions = BTreeMap::new();
        let mut count = 0;
        let mut payload_bytes = 0;
        while let Some(row) = stream
            .try_next()
            .await
            .map_err(|_| CaptureError::Unavailable)?
        {
            count += 1;
            let payload = row.get_str("payload").map_err(|_| CaptureError::Corrupt)?;
            payload_bytes += payload.len();
            if !measured_preview_scan(count, payload_bytes, row_limit, MAX_PAYLOAD_BYTES) {
                return Err(CaptureError::Unavailable);
            }
            retain(&mut positions, &row, self.decode)?;
        }
        drop(stream);
        Ok(positions)
    }
}

// formal: core — Keep the original sample versus conflict slots and reject a second primary row. | measured_preview_rules::measured_preview_retain
pub fn retain(
    positions: &mut Positions,
    row: &Document,
    decode: ReadObservation,
) -> Result<(), CaptureError> {
    let physical = row
        .get_str("physical_sample_id")
        .map_err(|_| CaptureError::Corrupt)?;
    let kind = row.get_str("kind").map_err(|_| CaptureError::Corrupt)?;
    let conflict = measured_index_source_kind(kind).ok_or(CaptureError::Corrupt)?;
    let evidence = decode(row, physical, conflict)?;
    let position = positions.entry(physical.to_owned()).or_default();
    match measured_preview_retain(conflict, position.sample.as_ref()) {
        RetainedSampleWrite::AddConflict => position.conflicts.push(evidence),
        RetainedSampleWrite::SetSample => position.sample = Some(evidence),
        RetainedSampleWrite::ReplaceAndRefuse => {
            position.sample = Some(evidence);
            return Err(CaptureError::Corrupt);
        }
    }
    Ok(())
}

// formal: core — Use the original timestamp and compare the actual sample and anchor series only inside the requested window. | measured_preview_rules::measured_preview_select_series
fn normalize(
    positions: &BTreeMap<String, Position>,
    anchor: &str,
    window: std::ops::Range<u64>,
) -> Result<Vec<MeasuredInterval>, CaptureError> {
    let anchor = positions
        .get(anchor)
        .and_then(|position| position.sample.as_ref())
        .ok_or(CaptureError::Unavailable)?;
    let mut selected = Vec::new();
    for position in positions.values() {
        let sample = valid_position(position)?;
        if measured_preview_select_series(
            window.start,
            window.end,
            sample.timestamp_ms(),
            || anchor.shares_physical_series(sample),
        ).map_err(|_| CaptureError::Corrupt)? {
            selected.push(if measured_preview_disputed(&position.conflicts) {
                CustodySample::Disputed(sample)
            } else {
                CustodySample::Undisputed(sample)
            });
        }
    }
    normalize_series(&selected).map_err(|_| CaptureError::Corrupt)
}

// formal: core — Accept each real conflict result only when the retained verification reports conflicting evidence. | measured_preview_rules::measured_preview_conflict
fn valid_position(position: &Position) -> Result<&RetainedObservation, CaptureError> {
    let sample = position.sample.as_ref().ok_or(CaptureError::Corrupt)?;
    if position
        .conflicts
        .iter()
        .any(|other| !measured_preview_conflict(sample.verify_retained_replay(other)))
    {
        return Err(CaptureError::Corrupt);
    }
    Ok(sample)
}

// formal: core — Keep a valid retained sample disputed exactly when its original conflict list is nonempty. | measured_preview_rules::measured_preview_disputed
pub fn custody_samples(
    positions: &BTreeMap<String, Position>,
) -> Result<Vec<CustodySample<'_>>, CaptureError> {
    positions
        .values()
        .map(|position| {
            let sample = valid_position(position)?;
            Ok(if measured_preview_disputed(&position.conflicts) {
                CustodySample::Disputed(sample)
            } else {
                CustodySample::Undisputed(sample)
            })
        })
        .collect()
}

// formal: core — Serialize the original interval fields using the proved outcome and numeric values. | measured_preview_rules::measured_preview_interval
fn encode_interval(interval: &MeasuredInterval) -> Value {
    let mut record = json!({
        "policy_version": interval.policy_version,
        "metric": interval.metric,
        "from_ms": interval.from_ms,
        "to_ms": interval.to_ms,
        "evidence_sha256": interval.evidence_sha256,
    });
    match measured_preview_interval(interval.quantity) {
        PreviewInterval::Cpu {
            significand,
            exponent,
        } => {
            record["status"] = json!("measured");
            record["quantity"] = json!({"cpu_seconds": {
                "significand": significand.to_string(), "exponent": exponent,
            }});
        }
        PreviewInterval::Bytes(value) => {
            record["status"] = json!("measured");
            record["quantity"] = json!({"byte_milliseconds": value.to_string()});
        }
        PreviewInterval::Unresolved(reason) => {
            record["status"] = json!("unresolved");
            record["reason"] = json!(reason);
        }
    }
    record
}
