//! Check shard membership, discovery, and exact capacity in one read snapshot.
use super::{
    model::{
        canonical_number, open, open_versioned, DayDirectory, HourDirectory, Projection,
        SeriesManifest, HOUR_MS, MAX_SERIES_HOUR_ROWS,
    },

    preview::{retain, Positions, MAX_ROWS},
    reader::{BucketQuery, IndexedReader},
    root_store::TransactionError,
    sharded_capacity::{DayDirectory as Calendar, PermitDirectory, SamplePartition, SHARDS},
    sharded_generation as keys, CaptureError,
};
use crate::measured_index_root_rules::{measured_index_manifest_read, IndexedManifestRead};
use crate::measured_index_reader_rules::{
    measured_index_count_read, measured_index_discovery, measured_index_first_occurrence,
    measured_index_hour_belongs, measured_index_inclusive_time, measured_index_manifest_set,
    measured_index_manifest_registration, measured_index_parent_day, measured_index_required_permit,
    measured_index_permit_usage, measured_index_read_span, measured_index_shard_identity,
    measured_index_sharded_scope,
};
use mongodb::{bson::{doc, Document}, options::ReadConcern, ClientSession};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    time::Duration,
};

const MAX_MANIFEST_BYTES: usize = 48 * 1024 * 1024;
pub type Roots = BTreeMap<u8, keys::ShardRoot>;
pub type Hours = BTreeMap<u8, HourDirectory>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub used: usize,
}

struct ManifestRef {
    shard: u8,
    id: String,
    digest: Option<String>,
}

impl IndexedReader<'_> {
    // formal: core — Keep the original selected-row limit and inclusive support timestamps. | measured_index_reader_rules::measured_index_inclusive_time
    pub(super) async fn read_sharded_range(
        &self,
        root: &keys::ShardedGeneration,
        range: RangeInclusive<u64>,
        scope: Option<String>,
        series: Option<String>,
        session: &mut ClientSession,
    ) -> Result<Positions, TransactionError> {
        let mut metadata = 0;
        let roots = self.read_shard_roots(root, session, &mut metadata).await?;
        let mut selected: BTreeSet<_> = series.into_iter().collect();
        let mut hours = BTreeMap::new();
        for hour in range.start() / HOUR_MS..=range.end() / HOUR_MS {
            let current = self
                .read_shard_hours(root.generation, &roots, hour, session, &mut metadata)
                .await?;
            if let Some(scope) = &scope {
                for directory in current.values() {
                    if let Some(found) = directory.scopes.get(scope) {
                        selected.extend(found.iter().cloned());
                    }
                }
            }
            if !measured_index_read_span(0, selected.len() as u64, MAX_ROWS as u64) {
                return Err(CaptureError::Unavailable.into());
            }
            hours.insert(hour, current);
        }

        let mut positions = BTreeMap::new();
        let mut budget = (0, 0);
        for (hour, directories) in hours {
            for series in &selected {
                let rows = self
                    .read_shard_bucket(
                        root.generation,
                        hour,
                        series,
                        &directories,
                        session,
                        &mut metadata,
                        &mut budget,
                    )
                    .await?;
                for (point, source) in rows {
                    if measured_index_inclusive_time(*range.start(), *range.end(), point.keys.timestamp_ms) {
                        retain(&mut positions, &source, self.decode)?;
                    }
                }
            }
        }
        Ok(positions)
    }

    // formal: core — Forward the rooted coordinate to the exact permit-checked snapshot. | measured_index_reader_rules::measured_index_permit_usage
    pub(super) async fn read_sharded_point_bucket(
        &self,
        root: &keys::ShardedGeneration,
        hour: u64,
        series: &str,
        session: &mut ClientSession,
        budget: &mut (usize, usize),
    ) -> Result<Vec<(Projection, Document)>, TransactionError> {
        let mut metadata = 0;
        let roots = self.read_shard_roots(root, session, &mut metadata).await?;
        let directories = self
            .read_shard_hours(root.generation, &roots, hour, session, &mut metadata)
            .await?;
        self.read_shard_bucket(
            root.generation,
            hour,
            series,
            &directories,
            session,
            &mut metadata,
            budget,
        )
        .await
    }

    // formal: core — Check every original shard ID against the decoded slot. | measured_index_reader_rules::measured_index_shard_identity
    pub async fn read_shard_roots(
        &self,
        root: &keys::ShardedGeneration,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<Roots, TransactionError> {
        let ids: BTreeMap<_, _> = (0..SHARDS)
            .map(|shard| (keys::shard_id(root.generation, shard), shard))
            .collect();
        let mut cursor = self
            .shard_snapshot(ids.keys().map(String::as_str).collect(), session)
            .await?;
        let mut observed = Vec::with_capacity(usize::from(SHARDS));
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            let id = measure(&row, metadata)?;
            let shard: keys::ShardRoot =
                open_versioned(&row, id, root.generation, keys::VERSION, None)?;
            if !measured_index_shard_identity(ids.get(id).copied(), shard.shard) {
                return Err(CaptureError::Corrupt.into());
            }
            observed.push(shard);
        }
        let roots = root.verify_shards(observed, false)?;
        let days: BTreeSet<_> = roots
            .values()
            .flat_map(|shard| shard.days.keys())
            .map(|day| canonical_number(day).ok_or(CaptureError::Corrupt))
            .collect::<Result<_, _>>()?;
        let calendar: Calendar = self
            .roots
            .authority(
                &keys::calendar_id(root.generation),
                root.generation,
                true,
                session,
            )
            .await?
            .ok_or(CaptureError::Corrupt)?;
        calendar.verify_days(&days)?;
        Ok(roots)
    }

    // formal: core — Supply the exact UTC day and the original hour. | measured_index_reader_rules::measured_index_parent_day
    async fn read_shard_hours(
        &self,
        generation: u64,
        roots: &Roots,
        hour: u64,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<Hours, TransactionError> {
        let days = self
            .read_shard_days(generation, roots, measured_index_parent_day(hour), session, metadata)
            .await?;
        self.read_shard_hour_documents(generation, hour, &days, session, metadata)
            .await
    }

    // formal: core — Reject empty day directories and actual keys outside the requested day. | measured_index_reader_rules::measured_index_hour_belongs
    pub async fn read_shard_days(
        &self,
        generation: u64,
        roots: &Roots,
        day: u64,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<BTreeMap<u8, DayDirectory>, TransactionError> {
        let day_key = day.to_string();
        let days: BTreeMap<_, DayDirectory> = self
            .read_shard_documents(
                generation,
                roots.iter().map(|(&shard, root)| ManifestRef {
                    shard,
                    id: keys::day_id(generation, shard, day),
                    digest: root.days.get(&day_key).cloned(),
                }),
                session,
                metadata,
            )
            .await?;
        if days.values().any(|directory| {
            let first_invalid = directory.hours.keys()
                .find(|key| !measured_index_hour_belongs(day, canonical_number(key)));
            !measured_index_discovery(directory.hours.len(), first_invalid.map(String::as_str))
        }) {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(days)
    }

    // formal: core — Require all original discovered series in the requested hour. | measured_index_reader_rules::measured_index_discovery
    pub async fn read_shard_hour_documents(
        &self,
        generation: u64,
        hour: u64,
        days: &BTreeMap<u8, DayDirectory>,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<Hours, TransactionError> {
        let hour_key = hour.to_string();
        let hours: Hours = self
            .read_shard_documents(
                generation,
                (0..SHARDS).map(|shard| ManifestRef {
                    shard,
                    id: keys::hour_id(generation, shard, hour),
                    digest: days
                        .get(&shard)
                        .and_then(|day| day.hours.get(&hour_key))
                        .cloned(),
                }),
                session,
                metadata,
            )
            .await?;
        if hours.values().any(|directory| {
            directory.scopes.values().any(|series| {
                let first_unknown = series.iter().find(|&id| !directory.series.contains_key(id));
                !measured_index_discovery(series.len(), first_unknown.map(String::as_str))
            })
        }) {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(hours)
    }

    #[allow(clippy::too_many_arguments)]
    // formal: core — Enforce exact leaf capacity, shard attribution and retained permit occupancy. | measured_index_reader_rules::measured_index_permit_usage
    pub async fn read_shard_bucket(
        &self,
        generation: u64,
        hour: u64,
        series: &str,
        directories: &Hours,
        session: &mut ClientSession,
        metadata: &mut usize,
        budget: &mut (usize, usize),
    ) -> Result<Vec<(Projection, Document)>, TransactionError> {
        let manifests: BTreeMap<_, SeriesManifest> = self
            .read_shard_documents(
                generation,
                (0..SHARDS).map(|shard| ManifestRef {
                    shard,
                    id: keys::series_id(generation, shard, hour, series),
                    digest: directories
                        .get(&shard)
                        .and_then(|d| d.series.get(series))
                        .cloned(),
                }),
                session,
                metadata,
            )
            .await?;
        let mut shards = BTreeMap::new();
        let mut leaves = BTreeMap::new();
        for (shard, manifest) in manifests {
            for (id, digest) in manifest.leaves {
                if !measured_index_manifest_registration(leaves.len(), MAX_SERIES_HOUR_ROWS, || {
                    shards.insert(id.clone(), shard)
                }) {
                    return Err(CaptureError::Corrupt.into());
                }
                leaves.insert(id, digest);
            }
        }
        let rows = self
            .read_verified_bucket(
                BucketQuery {
                    generation,
                    hour,
                    series,
                    leaves,
                },
                |point| {
                    let sample = SamplePartition::for_sample(&point.keys.physical_sample_id);
                    let scope = point.scope()?;
                    let discovered = directories
                        .get(&sample.preferred)
                        .and_then(|dir| dir.scopes.get(&scope))
                        .is_some_and(|found| found.contains(series));
                    Ok(measured_index_sharded_scope(
                        point.permit_segment, shards.get(&point.source_row_id).copied(),
                        sample.preferred, discovered,
                    ))
                },
                session,
                budget,
            )
            .await?;
        let expected = series_usage(&rows)?;
        let directory: Option<PermitDirectory> = self
            .roots
            .authority(
                &keys::permits_id(generation, hour, series),
                generation,
                true,
                session,
            )
            .await?;
        let segments = self
            .read_permit_segments(generation, hour, series, true, session)
            .await?;
        let expected_usage: Vec<_> = expected.iter().map(|(&segment, &used)| (segment, used)).collect();
        let retained_usage: Vec<_> = segments.iter().map(|(&segment, &used)| (segment, used)).collect();
        if !measured_index_permit_usage(directory.is_some(), &expected_usage, &retained_usage) {
            return Err(CaptureError::Corrupt.into());
        }
        if let Some(directory) = directory {
            directory.verify_usage(&segments)?;
        }
        Ok(rows)
    }

    // formal: core — Refuse an unexpected document or any missing required manifest. | measured_index_reader_rules::measured_index_manifest_set
    async fn read_shard_documents<T: Serialize + DeserializeOwned>(
        &self,
        generation: u64,
        refs: impl IntoIterator<Item = ManifestRef>,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<BTreeMap<u8, T>, TransactionError> {
        let mut refs: BTreeMap<_, _> = refs
            .into_iter()
            .map(|r| (r.id, (r.shard, r.digest)))
            .collect();
        let mut cursor = self
            .shard_snapshot(refs.keys().map(String::as_str).collect(), session)
            .await?;
        let mut documents = BTreeMap::new();
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            let id = measure(&row, metadata)?;
            let (shard, expected) = refs.remove(id).ok_or(CaptureError::Corrupt)?;
            let IndexedManifestRead::Open { row, digest } =
                measured_index_manifest_read(Some(&row), expected.as_deref())
            else {
                return Err(CaptureError::Corrupt.into());
            };
            let document = open(row, id, generation, Some(digest))?;
            if !measured_index_first_occurrence(documents.insert(shard, document).as_ref()) {
                return Err(CaptureError::Corrupt.into());
            }
        }
        let first_missing = refs.values().find_map(|(_, digest)| digest.as_deref());
        if !measured_index_manifest_set(first_missing) {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(documents)
    }

    // formal: core — Bind every actual permit document to its original key and version in the retained read mode. | measured_index_model_rules::measured_index_envelope
    pub async fn read_permit_segments(
        &self,
        generation: u64,
        hour: u64,
        series: &str,
        snapshot: bool,
        session: &mut ClientSession,
    ) -> Result<BTreeMap<u8, usize>, TransactionError> {
        let ids: BTreeMap<_, _> = (0..SHARDS)
            .map(|slot| (keys::segment_id(generation, hour, series, slot), slot))
            .collect();
        let selected: Vec<_> = ids.keys().map(String::as_str).collect();
        let mut action = self.roots.manifests.find(doc! {"_id": {"$in": selected}});
        if snapshot {
            action = action.read_concern(ReadConcern::snapshot());
        }
        let mut cursor = action.session(&mut *session).await?;
        let mut usage = BTreeMap::new();
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            let id = row.get_str("_id").map_err(|_| CaptureError::Corrupt)?;
            let slot = *ids.get(id).ok_or(CaptureError::Corrupt)?;
            let segment: Segment = open_versioned(&row, id, generation, keys::VERSION, None)?;
            if !measured_index_first_occurrence(usage.insert(slot, segment.used).as_ref()) {
                return Err(CaptureError::Corrupt.into());
            }
        }
        Ok(usage)
    }

    // formal: blocked — MongoDB Collection::find and SessionCursor execute the exact snapshot read for measured_index_shard_identity and measured_index_manifest_set. | mongo::indexed_reader_queries_only_the_requested_shard_rows
    async fn shard_snapshot(
        &self,
        ids: Vec<&str>,
        session: &mut ClientSession,
    ) -> Result<mongodb::SessionCursor<Document>, TransactionError> {
        self.roots.manifests.find(doc! {"_id": {"$in": ids}})
            .read_concern(ReadConcern::snapshot())
            .max_time(Duration::from_secs(10))
            .session(session)
            .await.map_err(Into::into)
    }
}

// formal: core — Account for the actual BSON payload bytes preceding ID lookup. | measured_index_reader_rules::measured_index_count_read
fn measure<'a>(row: &'a Document, metadata: &mut usize) -> Result<&'a str, CaptureError> {
    let payload = row.get_str("payload").map_err(|_| CaptureError::Corrupt)?;
    let count = measured_index_count_read(*metadata, payload.len(), MAX_MANIFEST_BYTES);
    *metadata = count.counted.ok_or(CaptureError::Unavailable)?;
    if !count.within_limit {
        return Err(CaptureError::Unavailable);
    }
    row.get_str("_id").map_err(|_| CaptureError::Corrupt)
}

// formal: core — Count each verified projection for its actual permit slot. | measured_index_reader_rules::measured_index_required_permit
fn series_usage(rows: &[(Projection, Document)]) -> Result<BTreeMap<u8, usize>, CaptureError> {
    let mut usage = BTreeMap::new();
    for (point, _) in rows {
        let segment = measured_index_required_permit(point.permit_segment)
            .map_err(|_| CaptureError::Corrupt)?;
        let count = usage.entry(segment).or_insert(0);
        *count = measured_index_count_read(*count, 1, usize::MAX)
            .counted.ok_or(CaptureError::Unavailable)?;
    }
    Ok(usage)
}
