//! Independently certify source order, directory membership, and capacity.
use super::{
    backfill::{certified_scopes, IndexedBackfill, IndexedBackfillTransactions},
    model::{canonical_number, open, signed, Certification, Generation, Phase, Projection},
    root_store::{store_error, TransactionError},
    sharded_capacity::SamplePartition,
    sharded_generation::{predecessor_id, ShardedGeneration},
    CaptureError,
};
use crate::{
    measured_index_backfill_rules::{
        measured_index_backfill_row_total, measured_index_certified_predecessor,
        measured_index_certified_shard_rows, measured_index_certified_stream,
        measured_index_certify_permitted_projection, measured_index_nonempty_directory,
        measured_index_previous_epoch, measured_index_retained_certificate,
        IndexedRetainedCertificate,
    },
    measured_index_model_rules::{measured_index_same_projection, IndexedProjectionEvidence},
    measured_index_writer_rules::measured_index_write_increment,
};
use mongodb::{bson::doc, options::ReadConcern, ClientSession};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

impl<T: IndexedBackfillTransactions> IndexedBackfill<'_, T> {
    // formal: core — Reuse the actual retained certificate only when the sharded root is Ready. | measured_index_backfill_rules::measured_index_retained_certificate
    pub(super) async fn certify_sharded(
        &self,
        mut root: ShardedGeneration,
        snapshot: &mut ClientSession,
    ) -> Result<Certification, CaptureError> {
        match measured_index_retained_certificate(
            root.phase == Phase::Ready,
            root.certification.take(),
        ) {
            IndexedRetainedCertificate::Build(original) => root.certification = original,
            IndexedRetainedCertificate::Retain(certificate) => return Ok(certificate),
            IndexedRetainedCertificate::Corrupt => return Err(CaptureError::Corrupt),
        }
        let certification = self
            .certify_sharded_rows(&root, snapshot)
            .await
            .map_err(store_error)?;
        self.certify_sharded_directories(&root, snapshot)
            .await
            .map_err(store_error)?;
        self.finish_sharded(root, certification).await
    }

    // formal: core — Require the exact scoped stream and the actual predecessor certificate lineage. | measured_index_backfill_rules::measured_index_certified_predecessor
    async fn certify_sharded_rows(
        &self,
        root: &ShardedGeneration,
        snapshot: &mut ClientSession,
    ) -> Result<Certification, TransactionError> {
        let mut originals = self
            .writer
            .reader
            .originals
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .read_concern(ReadConcern::snapshot())
            .max_time(Duration::from_secs(60))
            .session(&mut *snapshot)
            .await?;
        let mut projections = self.writer.reader.projections
            .find(doc! {"$or": [
                {"generation": signed(root.generation)?},
                {"_id": {"$gte": format!("{}:", root.generation), "$lt": format!("{};", root.generation)}},
            ]})
            .sort(doc! {"_id": 1})
            .read_concern(ReadConcern::snapshot())
            .max_time(Duration::from_secs(60))
            .session(&mut *snapshot)
            .await?;
        let mut expected = Sha256::new();
        let mut observed = Sha256::new();
        let mut count = 0_u64;
        while let Some(original) = originals.next(&mut *snapshot).await.transpose()? {
            let row = projections
                .next(&mut *snapshot)
                .await
                .transpose()?
                .ok_or(CaptureError::Corrupt)?;
            let source =
                Projection::from_source(root.generation, &original, self.writer.reader.decode)?;
            let mut projected = Projection::decode(&row)?;
            if !measured_index_certify_permitted_projection(projected.permit_segment, || {
                projected.permit_segment = None;
                measured_index_same_projection(
                    &IndexedProjectionEvidence::from(&source),
                    &IndexedProjectionEvidence::from(&projected),
                )
            }) {
                return Err(CaptureError::Corrupt.into());
            }
            expected.update(source.leaf()?.as_bytes());
            observed.update(projected.leaf()?.as_bytes());
            count = measured_index_write_increment(count).ok_or(CaptureError::Unavailable)?;
        }
        let ordered_sha256 = format!("{:x}", expected.finalize());
        let trailing_projection = projections
            .next(&mut *snapshot)
            .await
            .transpose()?
            .is_some();
        if !measured_index_certified_stream(
            trailing_projection,
            count,
            root.backfilled_rows,
            &ordered_sha256,
            || format!("{:x}", observed.finalize()),
        ) {
            return Err(CaptureError::Corrupt.into());
        }
        if let Some(predecessor) = &root.predecessor_sha256 {
            let id = predecessor_id(root.generation);
            let row = self
                .writer
                .reader
                .roots
                .manifests
                .find_one(doc! {"_id": &id})
                .read_concern(ReadConcern::snapshot())
                .session(&mut *snapshot)
                .await?
                .ok_or(CaptureError::Corrupt)?;
            let epoch =
                measured_index_previous_epoch(root.generation).ok_or(CaptureError::Corrupt)?;
            let previous: Generation = open(&row, &id, epoch, Some(predecessor))?;
            previous.validate()?;
            if !measured_index_certified_predecessor(
                root.generation,
                count,
                previous.generation,
                previous.rows,
                previous.phase == Phase::Ready,
                &root.writer_floor_sha256,
                &previous.writer_floor_sha256,
            ) {
                return Err(CaptureError::Corrupt.into());
            }
        }
        Ok(Certification {
            original_rows: count,
            ordered_sha256,
        })
    }

    // formal: core — Require the actual retained scope and row counts for all sharded directories. | measured_index_backfill_rules::measured_index_certified_shard_rows
    async fn certify_sharded_directories(
        &self,
        root: &ShardedGeneration,
        snapshot: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let roots = self
            .writer
            .reader
            .read_shard_roots(root, snapshot, &mut 0)
            .await?;
        let days: BTreeSet<_> = roots
            .values()
            .flat_map(|shard| shard.days.keys())
            .map(|value| canonical_number(value).ok_or(CaptureError::Corrupt))
            .collect::<Result<_, _>>()?;
        let mut counts = BTreeMap::<u8, u64>::new();
        for day in days {
            let directories = self
                .writer
                .reader
                .read_shard_days(root.generation, &roots, day, snapshot, &mut 0)
                .await?;
            let hours: BTreeSet<_> = directories
                .values()
                .flat_map(|directory| directory.hours.keys())
                .map(|value| canonical_number(value).ok_or(CaptureError::Corrupt))
                .collect::<Result<_, _>>()?;
            for hour in hours {
                let directories = self
                    .writer
                    .reader
                    .read_shard_hour_documents(
                        root.generation,
                        hour,
                        &directories,
                        snapshot,
                        &mut 0,
                    )
                    .await?;
                let series: BTreeSet<_> = directories
                    .values()
                    .flat_map(|dir| dir.series.keys())
                    .collect();
                let mut scopes = BTreeMap::<u8, BTreeMap<String, BTreeSet<String>>>::new();
                for series in series {
                    let rows = self
                        .writer
                        .reader
                        .read_shard_bucket(
                            root.generation,
                            hour,
                            series,
                            &directories,
                            snapshot,
                            &mut 0,
                            &mut (0, 0),
                        )
                        .await?;
                    if !measured_index_nonempty_directory(rows.len(), usize::MAX) {
                        return Err(CaptureError::Corrupt.into());
                    }
                    for (point, _) in rows {
                        let shard =
                            SamplePartition::for_sample(&point.keys.physical_sample_id).preferred;
                        let count = counts.entry(shard).or_default();
                        *count = measured_index_write_increment(*count)
                            .ok_or(CaptureError::Unavailable)?;
                        scopes
                            .entry(shard)
                            .or_default()
                            .entry(point.scope()?)
                            .or_default()
                            .insert(series.clone());
                    }
                }
                for (shard, directory) in directories {
                    if !certified_scopes(scopes.remove(&shard).as_ref(), &directory.scopes) {
                        return Err(CaptureError::Corrupt.into());
                    }
                }
                if measured_index_nonempty_directory(scopes.len(), usize::MAX) {
                    return Err(CaptureError::Corrupt.into());
                }
            }
        }
        let count_values: Vec<_> = counts.values().copied().collect();
        let observed =
            measured_index_backfill_row_total(&count_values).ok_or(CaptureError::Unavailable)?;
        let shard_rows: Vec<_> = roots
            .values()
            .map(|root| (root.rows, counts.get(&root.shard).copied()))
            .collect();
        if !measured_index_certified_shard_rows(root.backfilled_rows, observed, &shard_rows) {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(())
    }
}
