//! Resume a paused backfill, then independently certify source and manifest custody.
use super::{
    model::*,
    root_store::{store_error, ActiveGeneration, TransactionError},
    writer::IndexedWriter,
    CaptureError,
};
use crate::{
    measured_index_backfill_rules::{
        measured_index_backfill_committed, measured_index_backfill_cursor,
        measured_index_backfill_page, measured_index_certified_count,
        measured_index_certified_stream, measured_index_nonempty_directory,
        measured_index_retained_certificate, measured_index_same_certification_directory,
        measured_index_same_certification_root, measured_index_same_certification_scope,
        IndexedBackfillCommit, IndexedBackfillCursor, IndexedBackfillPage,
        IndexedRetainedCertificate,
    },
    measured_index_generation_rules::{IndexedCertificate, IndexedGenerationEvidence},
    measured_index_model_rules::{measured_index_same_projection, IndexedProjectionEvidence},
    measured_index_reader_rules::measured_index_hour_belongs,
    measured_index_writer_rules::measured_index_write_increment,
};
use mongodb::{bson::doc, error::Error, options::ReadConcern, Client, ClientSession};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub(super) const BACKFILL_ROWS: i64 = 32;

#[async_trait::async_trait]
pub trait IndexedBackfillTransactions: Sync {
    async fn start(&self, session: &mut ClientSession) -> Result<(), Error>;
    async fn abort(&self, session: &mut ClientSession);
    async fn commit(&self, session: &mut ClientSession) -> IndexedBackfillCommit;
}

pub struct IndexedBackfill<'a, T> {
    pub writer: IndexedWriter<'a>,
    pub client: &'a Client,
    pub transactions: T,
}

impl<T: IndexedBackfillTransactions> IndexedBackfill<'_, T> {
    // formal: core — Preserve the result only from the original confirmed commit. | measured_index_backfill_rules::measured_index_backfill_committed
    pub async fn advance(&self) -> Result<(u64, bool), CaptureError> {
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        self.transactions
            .start(&mut session)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let result = match self.advance_inner(&mut session).await {
            Ok(result) => result,
            Err(error) => {
                self.transactions.abort(&mut session).await;
                return Err(store_error(error));
            }
        };
        measured_index_backfill_committed(self.transactions.commit(&mut session).await, result)
            .ok_or(CaptureError::Unavailable)
    }

    // formal: core — Choose the read and write step from the actual retained phase and page length. | measured_index_backfill_rules::measured_index_backfill_page
    async fn advance_inner(
        &self,
        session: &mut ClientSession,
    ) -> Result<(u64, bool), TransactionError> {
        let mut root = match self
            .writer
            .reader
            .roots
            .active_generation(session, false)
            .await?
        {
            ActiveGeneration::Legacy(root) => root,
            ActiveGeneration::Sharded(root) => {
                return self.advance_sharded(root, session).await;
            }
        };
        let ready = root.phase == Phase::Ready;
        if let IndexedBackfillPage::Done(count) =
            measured_index_backfill_page(root.rows, ready, None)
        {
            return Ok((count, true));
        }
        let previous = digest(&root)?;
        let filter = match measured_index_backfill_cursor(root.cursor.as_deref()) {
            IndexedBackfillCursor::Start => doc! {},
            IndexedBackfillCursor::After(cursor) => doc! {"_id": {"$gt": cursor}},
        };
        let mut cursor = self
            .writer
            .reader
            .originals
            .find(filter)
            .sort(doc! {"_id":1})
            .limit(BACKFILL_ROWS)
            .session(&mut *session)
            .await?;
        let mut rows = Vec::new();
        while let Some(source) = cursor.next(&mut *session).await.transpose()? {
            rows.push(Projection::from_source(
                root.generation,
                &source,
                self.writer.reader.decode,
            )?);
        }
        drop(cursor);
        if let IndexedBackfillPage::Done(count) =
            measured_index_backfill_page(root.rows, ready, Some(rows.len()))
        {
            return Ok((count, true));
        }
        for projection in rows {
            self.writer
                .insert_projection(&mut root, &projection, session)
                .await?;
            root.cursor = Some(projection.source_row_id);
        }
        self.writer
            .publish_root(&mut root, &previous, session)
            .await?;
        Ok((root.rows, false))
    }

    // formal: core — Accept only the original retained proof or publish after matching the reread root and confirmed commit. | measured_index_backfill_rules::measured_index_same_certification_root
    pub async fn certify(&self) -> Result<Certification, CaptureError> {
        let mut snapshot = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let mut root = match self
            .writer
            .reader
            .roots
            .active_generation(&mut snapshot, true)
            .await
            .map_err(store_error)?
        {
            ActiveGeneration::Legacy(root) => root,
            ActiveGeneration::Sharded(root) => {
                return self.certify_sharded(root, &mut snapshot).await;
            }
        };
        match measured_index_retained_certificate(
            root.phase == Phase::Ready,
            root.certification.take(),
        ) {
            IndexedRetainedCertificate::Build(original) => root.certification = original,
            IndexedRetainedCertificate::Retain(certificate) => return Ok(certificate),
            IndexedRetainedCertificate::Corrupt => return Err(CaptureError::Corrupt),
        }
        let certification = self
            .certify_rows(&root, &mut snapshot)
            .await
            .map_err(store_error)?;
        self.certify_directories(&root, &mut snapshot)
            .await
            .map_err(store_error)?;
        let previous = digest(&root)?;
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        self.transactions
            .start(&mut session)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let result = async {
            let mut current = self.writer.reader.roots.root(&mut session, false).await?;
            let checked = IndexedGenerationEvidence {
                generation: root.generation,
                revision: root.revision,
                writer_floor: &root.writer_floor_sha256,
                predecessor: None,
                cursor: root.cursor.as_deref(),
                backfilled: root.rows,
                ready: root.phase == Phase::Ready,
                certification: root
                    .certification
                    .as_ref()
                    .map(|certificate| IndexedCertificate {
                        rows: certificate.original_rows,
                        digest: &certificate.ordered_sha256,
                    }),
            };
            let retained = IndexedGenerationEvidence {
                generation: current.generation,
                revision: current.revision,
                writer_floor: &current.writer_floor_sha256,
                predecessor: None,
                cursor: current.cursor.as_deref(),
                backfilled: current.rows,
                ready: current.phase == Phase::Ready,
                certification: current.certification.as_ref().map(|certificate| {
                    IndexedCertificate {
                        rows: certificate.original_rows,
                        digest: &certificate.ordered_sha256,
                    }
                }),
            };
            if !measured_index_same_certification_root(&checked, &retained, || {
                let checked_days: Vec<_> = root
                    .days
                    .iter()
                    .map(|(day, digest)| (day.as_str(), digest.as_str()))
                    .collect();
                let retained_days: Vec<_> = current
                    .days
                    .iter()
                    .map(|(day, digest)| (day.as_str(), digest.as_str()))
                    .collect();
                measured_index_same_certification_directory(&checked_days, &retained_days)
            }) {
                return Err(CaptureError::Unavailable.into());
            }
            current.phase = Phase::Ready;
            current.certification = Some(certification.clone());
            self.writer
                .publish_root(&mut current, &previous, &mut session)
                .await
        }
        .await;
        if let Err(error) = result {
            self.transactions.abort(&mut session).await;
            return Err(store_error(error));
        }
        measured_index_backfill_committed(
            self.transactions.commit(&mut session).await,
            certification,
        )
        .ok_or(CaptureError::Unavailable)
    }

    // formal: core — Check the actual matching projection stream, exhaust it and require the exact count and digest. | measured_index_backfill_rules::measured_index_certified_stream
    async fn certify_rows(
        &self,
        root: &Generation,
        session: &mut ClientSession,
    ) -> Result<Certification, TransactionError> {
        let mut originals = self
            .writer
            .reader
            .originals
            .find(doc! {})
            .sort(doc! {"_id":1})
            .read_concern(ReadConcern::snapshot())
            .max_time(Duration::from_secs(60))
            .session(&mut *session)
            .await?;
        // The projected stream is queried independently, including any stray generation.
        let mut projections = self
            .writer
            .reader
            .projections
            .find(doc! {})
            .sort(doc! {"_id":1})
            .read_concern(ReadConcern::snapshot())
            .max_time(Duration::from_secs(60))
            .session(&mut *session)
            .await?;
        let mut original_hash = Sha256::new();
        let mut projection_hash = Sha256::new();
        let mut count = 0_u64;
        while let Some(source) = originals.next(&mut *session).await.transpose()? {
            let expected =
                Projection::from_source(root.generation, &source, self.writer.reader.decode)?;
            let row = projections
                .next(&mut *session)
                .await
                .transpose()?
                .ok_or(CaptureError::Corrupt)?;
            let actual = Projection::decode(&row)?;
            if !measured_index_same_projection(
                &IndexedProjectionEvidence::from(&expected),
                &IndexedProjectionEvidence::from(&actual),
            ) {
                return Err(CaptureError::Corrupt.into());
            }
            original_hash.update(expected.leaf()?.as_bytes());
            projection_hash.update(actual.leaf()?.as_bytes());
            count = measured_index_write_increment(count).ok_or(CaptureError::Unavailable)?;
        }
        let ordered_sha256 = format!("{:x}", original_hash.finalize());
        let trailing_projection = projections.next(&mut *session).await.transpose()?.is_some();
        if !measured_index_certified_stream(
            trailing_projection,
            count,
            root.rows,
            &ordered_sha256,
            || format!("{:x}", projection_hash.finalize()),
        ) {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(Certification {
            original_rows: count,
            ordered_sha256,
        })
    }

    // formal: core — Require the actual directory contents to match every discovered scope and original row. | measured_index_backfill_rules::measured_index_same_certification_scope
    async fn certify_directories(
        &self,
        root: &Generation,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let mut count = 0_u64;
        for (day, expected) in &root.days {
            let day = canonical_number(day).ok_or(CaptureError::Corrupt)?;
            let directory: DayDirectory = self
                .writer
                .reader
                .roots
                .manifest(
                    &day_id(root.generation, day),
                    root.generation,
                    Some(expected),
                    true,
                    session,
                )
                .await?;
            if !measured_index_nonempty_directory(directory.hours.len(), HOURS_PER_DAY as usize) {
                return Err(CaptureError::Corrupt.into());
            }
            for hour in directory.hours.keys() {
                let hour = canonical_number(hour).ok_or(CaptureError::Corrupt)?;
                if !measured_index_hour_belongs(day, Some(hour)) {
                    return Err(CaptureError::Corrupt.into());
                }
                let directory = self.writer.reader.read_hour(root, hour, session).await?;
                let mut scopes = BTreeMap::<String, BTreeSet<String>>::new();
                for series in directory.series.keys() {
                    let mut budget = (0, 0);
                    let rows = self
                        .writer
                        .reader
                        .read_bucket(root, hour, series, &directory, session, &mut budget)
                        .await?;
                    if !measured_index_nonempty_directory(rows.len(), usize::MAX) {
                        return Err(CaptureError::Corrupt.into());
                    }
                    for (projection, _) in rows {
                        scopes
                            .entry(projection.scope()?)
                            .or_default()
                            .insert(series.clone());
                        count = measured_index_write_increment(count)
                            .ok_or(CaptureError::Unavailable)?;
                    }
                }
                if !certified_scopes(Some(&scopes), &directory.scopes) {
                    return Err(CaptureError::Corrupt.into());
                }
            }
        }
        if !measured_index_certified_count(false, count, root.rows) {
            return Err(CaptureError::Corrupt.into());
        }
        Ok(())
    }
}

// formal: core — Compare the same ordered scope keys and the original physical series in each scope. | measured_index_backfill_rules::measured_index_same_certification_scope
pub(super) fn certified_scopes(
    observed: Option<&BTreeMap<String, BTreeSet<String>>>,
    retained: &BTreeMap<String, BTreeSet<String>>,
) -> bool {
    let [observed, retained] = [observed, Some(retained)].map(|directory| {
        directory
            .into_iter()
            .flat_map(|scopes| scopes.iter())
            .flat_map(|(scope, series)| {
                // Keep a header for scope keys whose stored series set is empty.
                std::iter::once((scope.as_str(), "")).chain(
                    series
                        .iter()
                        .map(|series| (scope.as_str(), series.as_str())),
                )
            })
            .collect::<Vec<_>>()
    });
    measured_index_same_certification_scope(&observed, &retained)
}
