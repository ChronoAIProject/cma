//! Update capacity authority in the same transaction as an admitted projection.

use super::{
    model::{digest, signed, Phase, Projection},
    root_store::TransactionError,
    sharded_capacity::{DayDirectory, Permit, PermitDirectory, SamplePartition},
    sharded_generation::{
        calendar_id, permits_id, segment_id, shard_id, ShardRoot, ShardedGeneration, VERSION,
    },
    sharded_reader::Segment,
    writer::IndexedWriter,
    CaptureError,
};
use crate::{
    measured_index_reader_rules::measured_index_count_read,
    measured_index_root_rules::measured_index_ready_generation,
    measured_index_writer_rules::{
        measured_index_permit_directory_write, measured_index_shard_write,
        measured_index_sharded_write_order, measured_index_write_increment,
        IndexedShardedEffect, IndexedShardWrite, PermitDirectoryWrite,
    },
};
use mongodb::{bson::{doc, Document}, ClientSession};

impl IndexedWriter<'_> {
    // formal: core — Check the actual sharded generation phase before appending. | measured_index_root_rules::measured_index_ready_generation
    pub(super) async fn append_sharded(
        &self,
        generation: &ShardedGeneration,
        source: &Document,
        inserted: bool,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        measured_index_ready_generation(generation.generation, generation.phase == Phase::Ready)
            .ok_or(CaptureError::Unavailable)?;
        self.append_sharded_row(generation, source, inserted, session)
            .await
    }

    // formal: core — Keep the original sealed-root and shard precedence and follow the exact sharded write order. | measured_index_writer_rules::measured_index_sharded_write_order
    pub async fn append_sharded_row(
        &self,
        generation: &ShardedGeneration,
        source: &Document,
        inserted: bool,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let mut projection = Projection::from_source(generation.generation, source, self.reader.decode)?;
        let partition = SamplePartition::for_sample(&projection.keys.physical_sample_id);
        let id = shard_id(generation.generation, partition.preferred);
        let mut root: ShardRoot = self
            .reader.roots.authority(&id, generation.generation, false, session)
            .await?
            .ok_or(CaptureError::Corrupt)?;
        root.validate(generation.generation)?;
        match measured_index_shard_write(partition.preferred, root.shard, root.sealed) {
            IndexedShardWrite::Corrupt => return Err(CaptureError::Corrupt.into()),
            IndexedShardWrite::Sealed => return Err(CaptureError::Unavailable.into()),
            IndexedShardWrite::Use => {}
        }
        if !inserted {
            let stored = self
                .verify_existing_projection(&root.days, &projection, Some(root.shard), session)
                .await?;
            let segment = stored.permit_segment.ok_or(CaptureError::Corrupt)?;
            let series = &stored.keys.physical_series_id;
            let directory: PermitDirectory = self
                .reader.roots.authority(
                    &permits_id(root.generation, stored.hour(), series),
                    root.generation,
                    false,
                    session,
                )
                .await?
                .ok_or(CaptureError::Corrupt)?;
            let usage: Option<Segment> = self
                .reader.roots.authority(
                    &segment_id(root.generation, stored.hour(), series, segment),
                    root.generation,
                    false,
                    session,
                )
                .await?;
            if matches!(
                directory.selected(segment, usage.map(|row| row.used))?,
                Some(Permit::Register(_))
            ) {
                return Err(CaptureError::Corrupt.into());
            }
            return Ok(());
        }
        let previous = digest(&root)?;
        for effect in measured_index_sharded_write_order() {
            match effect {
                IndexedShardedEffect::RegisterDay => {
                    self.register_sharded_day(generation.generation, projection.day(), session)
                        .await?;
                }
                IndexedShardedEffect::ReservePermit => {
                    projection.permit_segment = Some(
                        self.consume_series_permit(
                            generation.generation,
                            projection.hour(),
                            &projection.keys.physical_series_id,
                            &partition,
                            session,
                        )
                        .await?,
                    );
                }
                IndexedShardedEffect::InsertProjection => {
                    self.insert_projection_at(&mut root.days, &projection, Some(root.shard), session)
                        .await?;
                }
                IndexedShardedEffect::PublishRoot => {
                    root.rows = measured_index_write_increment(root.rows).ok_or(CaptureError::Unavailable)?;
                    root.revision = measured_index_write_increment(root.revision)
                        .ok_or(CaptureError::Unavailable)?;
                    self.reader.roots.write_manifest(
                        &id,
                        generation.generation,
                        VERSION,
                        Some(&previous),
                        &root,
                        session,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    // formal: core — Retain the original calendar and register the actual day only once. | measured_index_capacity_rules::measured_index_day_admission
    pub(super) async fn register_sharded_day(
        &self,
        generation: u64,
        day: u64,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let id = calendar_id(generation);
        let mut calendar: DayDirectory = self
            .reader.roots.authority(&id, generation, false, session)
            .await?
            .ok_or(CaptureError::Corrupt)?;
        let previous = digest(&calendar)?;
        if calendar.register(day)? {
            self.reader.roots.write_manifest(
                &id,
                generation,
                VERSION,
                Some(&previous),
                &calendar,
                session,
            )
            .await?;
        }
        Ok(())
    }

    // formal: core — Check original permit directory and evidence before selecting and writing the segment. | measured_index_writer_rules::measured_index_permit_directory_write
    pub(super) async fn consume_series_permit(
        &self,
        generation: u64,
        hour: u64,
        series: &str,
        partition: &SamplePartition,
        session: &mut ClientSession,
    ) -> Result<u8, TransactionError> {
        let id = permits_id(generation, hour, series);
        let existing: Option<PermitDirectory> =
            self.reader.roots.authority(&id, generation, false, session).await?;
        if matches!(
            measured_index_permit_directory_write(existing.is_some(), None, None),
            PermitDirectoryWrite::ReadProjection,
        ) {
            // A previously spent series cannot initialize a new registry
            // after losing capacity records.
            let has_projection = self.reader.projections
                .find_one(doc! {"generation": signed(generation)?, "hour": signed(hour)?, "series": series})
                .session(&mut *session)
                .await?
                .is_some();
            let projection = Some(has_projection);
            let next = measured_index_permit_directory_write(existing.is_some(), projection, None);
            if matches!(next, PermitDirectoryWrite::Corrupt) {
                return Err(CaptureError::Corrupt.into());
            }
            let segments = self.reader.read_permit_segments(generation, hour, series, false, session)
                .await?;
            if matches!(
                measured_index_permit_directory_write(
                    existing.is_some(), projection, Some(!segments.is_empty()),
                ),
                PermitDirectoryWrite::Corrupt,
            ) {
                return Err(CaptureError::Corrupt.into());
            }
        }
        let previous = existing.as_ref().map(digest).transpose()?;
        let mut directory = existing.unwrap_or_default();
        let preferred = segment_id(generation, hour, series, partition.preferred);
        let observed: Option<Segment> = self
            .reader.roots.authority(&preferred, generation, false, session)
            .await?;
        let permit =
            match directory.selected(partition.preferred, observed.map(|record| record.used))? {
                Some(permit) => permit,
                None => {
                    let rows = self
                        .reader.read_permit_segments(generation, hour, series, false, session)
                        .await?;
                    directory
                        .alternative(partition.fallback, &rows)?
                        .ok_or(CaptureError::Unavailable)?
                }
            };
        let (slot, previous_segment, next) = match permit {
            Permit::Register(slot) => {
                directory.register(slot)?;
                self.reader.roots.write_manifest(
                    &id,
                    generation,
                    VERSION,
                    previous.as_deref(),
                    &directory,
                    session,
                )
                .await?;
                (slot, None, Segment { used: 1 })
            }
            Permit::Spend { segment, used } => (
                segment,
                Some(digest(&Segment { used })?),
                Segment {
                    used: measured_index_count_read(used, 1, usize::MAX)
                        .counted.ok_or(CaptureError::Unavailable)?,
                },
            ),
        };
        self.reader.roots.write_manifest(
            &segment_id(generation, hour, series, slot),
            generation,
            VERSION,
            previous_segment.as_deref(),
            &next,
            session,
        )
        .await?;
        Ok(slot)
    }

}
