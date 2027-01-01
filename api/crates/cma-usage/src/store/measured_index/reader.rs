//! Verify the complete expected leaf set independently of the projection query.

use super::{
    model::*,
    preview::{retain, Positions, MAX_ROWS},
    root_store::{store_error, ActiveGeneration, RootStore, TransactionError},
    CaptureError,
};
use crate::{
    measured_index_reader_rules::{
        measured_index_anchor_read, measured_index_bucket_probe, measured_index_count_read,
        measured_index_discovery, measured_index_first_occurrence, measured_index_inclusive_time,
        measured_index_original_read, measured_index_parent_day,
        measured_index_legacy_scope, measured_index_read_span, measured_index_reconciled_source,
        measured_index_same_leaf, measured_index_source_count, measured_index_support_window,
        measured_index_verified_projection,
        IndexedAnchorRead, IndexedBucketCoordinate, IndexedOriginalRead,
    },
    measured_index_root_rules::measured_index_ready_generation,
    sandbox_metrics::measured_evidence::{batch::EvidenceScope, coverage::SUPPORT_WINDOW_MS},
    usage_outbox_rules::same_outbox_text,
};
use mongodb::{bson::{doc, Document}, options::ReadConcern, ClientSession, Collection};
use std::{collections::{BTreeMap, BTreeSet}, time::Duration};

const MAX_READ_BYTES: usize = 16 * 1024 * 1024;
pub struct IndexedReader<'a> {
    pub roots: RootStore<'a>,
    pub projections: &'a Collection<Document>,
    pub originals: &'a Collection<Document>,
    pub decode: ReadObservation,
    pub sample_id: fn(&str) -> String,
}

pub(super) struct BucketQuery<'a> {
    pub generation: u64,
    pub hour: u64,
    pub series: &'a str,
    pub leaves: BTreeMap<String, String>,
}

impl IndexedReader<'_> {
    // formal: core — Require the retained source ID and original BSON source for reconciliation. | measured_index_reader_rules::measured_index_reconciled_source
    pub async fn verify_reconciled(
        &self,
        original: &mongodb::bson::Document,
        session: &mut ClientSession,
    ) -> Result<(), CaptureError> {
        let root = self
            .roots
            .active_generation(session, true)
            .await
            .map_err(store_error)?;
        let expected = Projection::from_source(ready_number(&root)?, original, self.decode)?;
        let rows = self
            .read_point_bucket(&root, &expected, session, &mut (0, 0))
            .await
            .map_err(store_error)?;
        if !rows.iter().any(|(projection, source)| {
            reconciled_source_matches(
                &projection.source_row_id, &expected.source_row_id, source, original,
            )
        }) {
            return Err(CaptureError::Corrupt);
        }
        Ok(())
    }

    // formal: core — Read the bounded support window from the original request and cutoff. | measured_index_reader_rules::measured_index_support_window
    pub async fn read_scope(
        &self,
        scope: &EvidenceScope,
        cutoff_ms: u64,
        session: &mut ClientSession,
    ) -> Result<Positions, CaptureError> {
        let (from, to) = measured_index_support_window(
            scope.from_ms, scope.to_ms, cutoff_ms, SUPPORT_WINDOW_MS,
        );
        self.read_range(
            from,
            to,
            Some(scope_id(&scope.owner_id, &scope.sandbox_id)?),
            None,
            session,
        )
        .await
        .map_err(store_error)
    }

    // formal: core — Recover a missing anchor through its verified bucket once. | measured_index_reader_rules::measured_index_anchor_read
    pub async fn read_anchor(
        &self,
        anchor: &str,
        from: u64,
        to: u64,
        session: &mut ClientSession,
    ) -> Result<Positions, CaptureError> {
        let root = self
            .roots
            .active_generation(session, true)
            .await
            .map_err(store_error)?;
        let generation = ready_number(&root)?;
        let original = self
            .originals
            .find_one(doc! {"_id": (self.sample_id)(anchor)})
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(|_| CaptureError::Unavailable)?
            .ok_or(CaptureError::Unavailable)?;
        let projection = Projection::from_source(generation, &original, self.decode)?;
        let mut positions = self
            .read_range(
                from,
                to,
                None,
                Some(projection.keys.physical_series_id.clone()),
                session,
            )
            .await
            .map_err(store_error)?;
        // The anchor may be outside the preview. Verify its entire bucket before
        // using its physical identity, including any competing attribution.
        if matches!(
            measured_index_anchor_read(positions.contains_key(anchor), false),
            IndexedAnchorRead::ReadBucket,
        ) {
            let mut budget = (0, 0);
            for (point, row) in self
                .read_point_bucket(&root, &projection, session, &mut budget)
                .await
                .map_err(store_error)?
            {
                if same_outbox_text(Some(&point.keys.physical_sample_id), Some(anchor)) {
                    retain(&mut positions, &row, self.decode)?;
                }
            }
            if matches!(
                measured_index_anchor_read(positions.contains_key(anchor), true),
                IndexedAnchorRead::Corrupt,
            ) {
                return Err(CaptureError::Corrupt);
            }
        }
        Ok(positions)
    }

    // formal: core — Bound the original range and retain only timestamps within it. | measured_index_reader_rules::measured_index_read_span
    async fn read_range(
        &self,
        from: u64,
        to: u64,
        scope: Option<String>,
        series: Option<String>,
        session: &mut ClientSession,
    ) -> Result<Positions, TransactionError> {
        if !measured_index_read_span(from, to, 900_000 + 2 * SUPPORT_WINDOW_MS) {
            return Err(CaptureError::Unavailable.into());
        }
        let generation = self.roots.active_generation(session, true).await?;
        ready_number(&generation)?;
        let root = match generation {
            ActiveGeneration::Legacy(root) => root,
            ActiveGeneration::Sharded(root) => {
                return self
                    .read_sharded_range(&root, from..=to, scope, series, session)
                    .await;
            }
        };
        let mut hours = BTreeMap::new();
        let mut selected = BTreeSet::new();
        if let Some(series) = series {
            selected.insert(series);
        }
        for hour in from / HOUR_MS..=to / HOUR_MS {
            let directory = self.read_hour(&root, hour, session).await?;
            if let Some(series) = scope.as_ref().and_then(|scope| directory.scopes.get(scope)) {
                selected.extend(series.iter().cloned());
            }
            hours.insert(hour, directory);
        }
        // Retain the full physical series in the support window, regardless of
        // the attribution on each point. This prevents cross-transfer pairing.
        let mut positions = BTreeMap::new();
        let mut budget = (0, 0);
        for (hour, directory) in hours {
            for series in &selected {
                for (projection, row) in self
                    .read_bucket(&root, hour, series, &directory, session, &mut budget)
                    .await?
                {
                    if measured_index_inclusive_time(from, to, projection.keys.timestamp_ms) {
                        retain(&mut positions, &row, self.decode)?;
                    }
                }
            }
        }
        Ok(positions)
    }

    // formal: core — Dispatch the actual retained root into the matching verified bucket read. | measured_index_reader_rules::measured_index_same_bucket
    async fn read_point_bucket(
        &self,
        root: &ActiveGeneration,
        point: &Projection,
        session: &mut ClientSession,
        budget: &mut (usize, usize),
    ) -> Result<Vec<(Projection, mongodb::bson::Document)>, TransactionError> {
        let hour = point.hour();
        let series = &point.keys.physical_series_id;
        match root {
            ActiveGeneration::Legacy(root) => {
                let directory = self.read_hour(root, hour, session).await?;
                self.read_bucket(root, hour, series, &directory, session, budget)
                    .await
            }
            ActiveGeneration::Sharded(root) => {
                self.read_sharded_point_bucket(root, hour, series, session, budget)
                    .await
            }
        }
    }

    // formal: core — Require actual discovery entries in the retained hour directory. | measured_index_reader_rules::measured_index_discovery
    pub async fn read_hour(
        &self,
        root: &Generation,
        hour: u64,
        session: &mut ClientSession,
    ) -> Result<HourDirectory, TransactionError> {
        let day = measured_index_parent_day(hour);
        let directory: DayDirectory = self
            .roots
            .manifest(
                &day_id(root.generation, day),
                root.generation,
                root.days.get(&day.to_string()).map(String::as_str),
                true,
                session,
            )
            .await?;
        let result: HourDirectory = self
            .roots
            .manifest(
                &hour_id(root.generation, hour),
                root.generation,
                directory.hours.get(&hour.to_string()).map(String::as_str),
                true,
                session,
            )
            .await?;
        if result.scopes.values().any(|series| {
            let first_unknown = series.iter().find(|&key| !result.series.contains_key(key));
            !measured_index_discovery(series.len(), first_unknown.map(String::as_str))
        }) {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(result)
    }

    // formal: core — Require the discovered original series and the legacy permit shape. | measured_index_reader_rules::measured_index_legacy_scope
    pub async fn read_bucket(
        &self,
        root: &Generation,
        hour: u64,
        series: &str,
        directory: &HourDirectory,
        session: &mut ClientSession,
        budget: &mut (usize, usize),
    ) -> Result<Vec<(Projection, mongodb::bson::Document)>, TransactionError> {
        let expected: SeriesManifest = self
            .roots
            .manifest(
                &series_id(root.generation, hour, series),
                root.generation,
                directory.series.get(series).map(String::as_str),
                true,
                session,
            )
            .await?;
        self.read_verified_bucket(
            BucketQuery {
                generation: root.generation,
                hour,
                series,
                leaves: expected.leaves,
            },
            |projection| {
                measured_index_legacy_scope(projection.permit_segment, || {
                    Ok(directory.scopes.get(&projection.scope()?).is_some_and(|set| set.contains(series)))
                })
            },
            session,
            budget,
        )
        .await
    }

    // formal: core — Check the original bucket, then the exact leaf and scope before accepting a row. | measured_index_reader_rules::measured_index_verified_projection
    pub(super) async fn read_verified_bucket(
        &self,
        query: BucketQuery<'_>,
        verified_scope: impl Fn(&Projection) -> Result<bool, CaptureError>,
        session: &mut ClientSession,
        budget: &mut (usize, usize),
    ) -> Result<Vec<(Projection, mongodb::bson::Document)>, TransactionError> {
        let limit = measured_index_bucket_probe(query.leaves.len(), MAX_SERIES_HOUR_ROWS)
            .ok_or(CaptureError::Corrupt)?;
        let mut cursor = self
            .projections
            .find(doc! {
                "generation": signed(query.generation)?, "hour": signed(query.hour)?, "series": query.series,
            })
            .sort(doc! {"timestamp_ms":1, "source_row_id":1})
            .limit(limit)
            .max_time(Duration::from_secs(10))
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await?;
        let mut remaining = query.leaves;
        let mut projections = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            let projection = Projection::decode(&row)?;
            let requested = IndexedBucketCoordinate {
                generation: query.generation, hour: query.hour, series: query.series,
            };
            let observed = IndexedBucketCoordinate {
                generation: projection.generation, hour: projection.hour(),
                series: &projection.keys.physical_series_id,
            };
            if !measured_index_verified_projection(
                requested,
                observed,
                || {
                    let retained = remaining.remove(&projection.source_row_id);
                    Ok(measured_index_same_leaf(retained.as_deref(), &projection.leaf()?))
                },
                || verified_scope(&projection),
            )? {
                return Err(CaptureError::Corrupt.into());
            }
            let rows = measured_index_count_read(budget.0, 1, MAX_ROWS);
            budget.0 = rows.counted.ok_or(CaptureError::Unavailable)?;
            if !rows.within_limit {
                return Err(CaptureError::Unavailable.into());
            }
            projections.push(projection);
        }
        match measured_index_original_read(remaining.len(), projections.len()) {
            IndexedOriginalRead::Corrupt => return Err(CaptureError::Corrupt.into()),
            IndexedOriginalRead::Empty => return Ok(Vec::new()),
            IndexedOriginalRead::Read => {}
        }
        let source_ids: Vec<_> = projections
            .iter()
            .map(|row| row.source_row_id.as_str())
            .collect();
        let mut cursor = self
            .originals
            .find(doc! {"_id": {"$in": source_ids}})
            .read_concern(ReadConcern::snapshot())
            .max_time(Duration::from_secs(10))
            .session(&mut *session)
            .await?;
        let mut originals = BTreeMap::new();
        while let Some(source) = cursor.next(&mut *session).await.transpose()? {
            let bytes = measured_index_count_read(
                budget.1,
                source.get_str("payload").map_err(|_| CaptureError::Corrupt)?.len(),
                MAX_READ_BYTES,
            );
            budget.1 = bytes.counted.ok_or(CaptureError::Unavailable)?;
            if !bytes.within_limit {
                return Err(CaptureError::Unavailable.into());
            }
            let id = source.get_str("_id").map_err(|_| CaptureError::Corrupt)?;
            if !measured_index_first_occurrence(originals.insert(id.to_owned(), source).as_ref()) {
                return Err(CaptureError::Corrupt.into());
            }
        }
        if !measured_index_source_count(projections.len(), originals.len()) {
            return Err(CaptureError::Corrupt.into());
        }
        projections
            .into_iter()
            .map(|projection| {
                let source = originals
                    .remove(&projection.source_row_id)
                    .ok_or(CaptureError::Corrupt)?;
                projection.verify_source(&source, self.decode)?;
                Ok((projection, source))
            })
            .collect()
    }
}

// formal: core — Return the original generation through the Ready gate. | measured_index_root_rules::measured_index_ready_generation
fn ready_number(root: &ActiveGeneration) -> Result<u64, CaptureError> {
    let (number, phase) = match root {
        ActiveGeneration::Legacy(root) => (root.generation, root.phase),
        ActiveGeneration::Sharded(root) => (root.generation, root.phase),
    };
    measured_index_ready_generation(number, phase == Phase::Ready)
        .ok_or(CaptureError::Unavailable)
}

// formal: core — Require the actual retained source ID before exact MongoDB BSON Document equality. | measured_index_reader_rules::measured_index_reconciled_source
fn reconciled_source_matches(retained_id: &str, expected_id: &str, retained: &Document, original: &Document) -> bool {
    measured_index_reconciled_source(retained_id, expected_id, || retained == original)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconciled_source_requires_exact_id_and_bson_document() {
        let original = doc! {"_id": "sample:one", "schema": 1_i64};
        let reordered = doc! {"schema": 1_i64, "_id": "sample:one"};
        let other_width = doc! {"_id": "sample:one", "schema": 1_i32};
        assert!(reconciled_source_matches("sample:one", "sample:one", &original, &original));
        assert!(reconciled_source_matches("sample:one", "sample:one", &reordered, &original));
        assert!(!reconciled_source_matches("sample:two", "sample:one", &original, &original));
        assert!(!reconciled_source_matches("sample:one", "sample:one", &other_width, &original));
    }
}
