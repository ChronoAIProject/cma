//! Maintain the authenticated discovery and exact leaf set in the source transaction.

use super::{
    model::*,
    reader::IndexedReader,
    root_store::{ActiveGeneration, TransactionError},
    sharded_generation,
    CaptureError,
};
use crate::{
    measured_index_model_rules::{measured_index_same_projection, IndexedProjectionEvidence},
    measured_index_reader_rules::{
        measured_index_same_leaf,
    },
    measured_index_root_rules::measured_index_ready_generation,
    measured_index_writer_rules::{
        measured_index_projection_write_order, measured_index_replay_permit,
        measured_index_writer_admit_projection, measured_index_writer_reconcile_path,
        measured_index_write_increment, IndexedProjectionWrite,
    },
};
use mongodb::{bson::{doc, Document}, ClientSession};
use std::collections::BTreeMap;

pub struct IndexedWriter<'a> {
    pub reader: IndexedReader<'a>,
}

struct ProjectionPath {
    day: String,
    hour: String,
    series: String,
}

impl ProjectionPath {
    // formal: core — Use the actual generation, optional shard, hour and series in the canonical key constructors. | measured_index_generation_rules::measured_index_key
    fn for_projection(projection: &Projection, shard: Option<u8>) -> Self {
        let generation = projection.generation;
        let day = projection.day();
        let hour = projection.hour();
        let series = &projection.keys.physical_series_id;
        if let Some(shard) = shard {
            Self {
                day: sharded_generation::day_id(generation, shard, day),
                hour: sharded_generation::hour_id(generation, shard, hour),
                series: sharded_generation::series_id(generation, shard, hour, series),
            }
        } else {
            Self {
                day: day_id(generation, day),
                hour: hour_id(generation, hour),
                series: series_id(generation, hour, series),
            }
        }
    }
}

impl IndexedWriter<'_> {
    // formal: core — Check retained generation admission before the original replay or insertion. | measured_index_root_rules::measured_index_ready_generation
    pub async fn append(
        &self,
        source: &Document,
        inserted: bool,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let mut root = match self.reader.roots.active_generation(session, false).await? {
            ActiveGeneration::Legacy(root) => root,
            ActiveGeneration::Sharded(root) => {
                return self.append_sharded(&root, source, inserted, session).await
            }
        };
        measured_index_ready_generation(root.generation, root.phase == Phase::Ready)
            .ok_or(CaptureError::Unavailable)?;
        let projection = Projection::from_source(root.generation, source, self.reader.decode)?;
        if !inserted {
            return self
                .verify_existing_projection(&root.days, &projection, None, session)
                .await
                .map(|_| ());
        }
        let previous = digest(&root)?;
        self.insert_projection(&mut root, &projection, session)
            .await?;
        self.publish_root(&mut root, &previous, session).await
    }

    // formal: core — Advance the retained revision before its guarded manifest replacement. | measured_index_writer_rules::measured_index_write_increment
    pub async fn publish_root(
        &self,
        root: &mut Generation,
        previous: &str,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        root.revision = measured_index_write_increment(root.revision)
            .ok_or(CaptureError::Unavailable)?;
        root.validate()?;
        self.reader.roots.replace_manifest(ROOT_ID, root.generation, Some(previous), root, session)
            .await?;
        Ok(())
    }

    // formal: core — Require the original compatible permit shape and complete retained projection. | measured_index_model_rules::measured_index_same_projection
    pub(super) async fn verify_existing_projection(
        &self,
        days: &BTreeMap<String, String>,
        projection: &Projection,
        shard: Option<u8>,
        session: &mut ClientSession,
    ) -> Result<Projection, TransactionError> {
        let row = self
            .reader.projections
            .find_one(doc! {"_id": projection.id()})
            .session(&mut *session)
            .await?
            .ok_or(CaptureError::Corrupt)?;
        let stored = Projection::decode(&row)?;
        let mut expected = projection.clone();
        if !measured_index_replay_permit(shard, stored.permit_segment) {
            return Err(CaptureError::Corrupt.into());
        }
        expected.permit_segment = stored.permit_segment;
        if !measured_index_same_projection(
            &IndexedProjectionEvidence::from(&expected),
            &IndexedProjectionEvidence::from(&stored),
        ) {
            return Err(CaptureError::Corrupt.into());
        }
        let ids = ProjectionPath::for_projection(&stored, shard);
        let (day, hour, series) = self.path(days, &stored, &ids, session).await?;
        if !measured_index_writer_reconcile_path(
            day.hours.get(&projection.hour().to_string()).map(String::as_str),
            || -> Result<bool, CaptureError> {
                Ok(hour.scopes.get(&projection.scope()?)
                    .is_some_and(|series| series.contains(&projection.keys.physical_series_id)))
            },
            || {
                Ok(measured_index_same_leaf(
                    series.leaves.get(&stored.source_row_id).map(String::as_str), &stored.leaf()?,
                ))
            },
        )? {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(stored)
    }

    // formal: core — Read the original day, hour and series in the same session against their retained digests. | measured_index_root_rules::measured_index_manifest_read
    async fn path(
        &self,
        days: &BTreeMap<String, String>,
        projection: &Projection,
        ids: &ProjectionPath,
        session: &mut ClientSession,
    ) -> Result<(DayDirectory, HourDirectory, SeriesManifest), TransactionError> {
        let generation = projection.generation;
        let day: DayDirectory = self
            .reader.roots.manifest(
                &ids.day,
                generation,
                days.get(&projection.day().to_string()).map(String::as_str),
                false,
                session,
            )
            .await?;
        let hour: HourDirectory = self
            .reader.roots.manifest(
                &ids.hour,
                generation,
                day.hours
                    .get(&projection.hour().to_string())
                    .map(String::as_str),
                false,
                session,
            )
            .await?;
        let series: SeriesManifest = self
            .reader.roots.manifest(
                &ids.series,
                generation,
                hour.series
                    .get(&projection.keys.physical_series_id)
                    .map(String::as_str),
                false,
                session,
            )
            .await?;
        Ok((day, hour, series))
    }

    // formal: core — Count one source row only after successful insertion. | measured_index_writer_rules::measured_index_write_increment
    pub async fn insert_projection(
        &self,
        root: &mut Generation,
        projection: &Projection,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        self.insert_projection_at(&mut root.days, projection, None, session)
            .await?;
        root.rows = measured_index_write_increment(root.rows).ok_or(CaptureError::Unavailable)?;
        Ok(())
    }

    // formal: core — Admit only a fresh bounded leaf and follow the exact projection write order. | measured_index_writer_rules::measured_index_projection_write_order
    pub(super) async fn insert_projection_at(
        &self,
        days: &mut BTreeMap<String, String>,
        projection: &Projection,
        shard: Option<u8>,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let generation = projection.generation;
        let ids = ProjectionPath::for_projection(projection, shard);
        let day_key = projection.day().to_string();
        let hour_key = projection.hour().to_string();
        let series_key = &projection.keys.physical_series_id;
        let (mut day, mut hour, mut series) = self.path(days, projection, &ids, session).await?;
        if !measured_index_writer_admit_projection(
            series.leaves.len(), MAX_SERIES_HOUR_ROWS,
            || -> Result<Option<String>, CaptureError> {
                Ok(series.leaves.insert(projection.source_row_id.clone(), projection.leaf()?))
            },
        )? {
            return Err(CaptureError::Unavailable.into());
        }
        for write in measured_index_projection_write_order() {
            match write {
                IndexedProjectionWrite::SeriesManifest => {
                    let sealed_series = self
                        .reader.roots.replace_manifest(
                            &ids.series,
                            generation,
                            hour.series.get(series_key).map(String::as_str),
                            &series,
                            session,
                        )
                        .await?;
                    hour.series.insert(series_key.clone(), sealed_series);
                    hour.scopes
                        .entry(projection.scope()?)
                        .or_default()
                        .insert(series_key.clone());
                }
                IndexedProjectionWrite::HourDirectory => {
                    let sealed_hour = self
                        .reader.roots.replace_manifest(
                            &ids.hour,
                            generation,
                            day.hours.get(&hour_key).map(String::as_str),
                            &hour,
                            session,
                        )
                        .await?;
                    day.hours.insert(hour_key.clone(), sealed_hour);
                }
                IndexedProjectionWrite::DayDirectory => {
                    let sealed_day = self
                        .reader.roots.replace_manifest(
                            &ids.day,
                            generation,
                            days.get(&day_key).map(String::as_str),
                            &day,
                            session,
                        )
                        .await?;
                    days.insert(day_key.clone(), sealed_day);
                }
                IndexedProjectionWrite::ProjectionRow => {
                    self.reader.projections
                        .insert_one(projection.document()?)
                        .session(&mut *session)
                        .await?;
                }
            }
        }
        Ok(())
    }
}
