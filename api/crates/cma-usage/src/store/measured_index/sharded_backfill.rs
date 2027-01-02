//! Explicit generation handoff and resumable copying of immutable originals.
use super::{
    backfill::{IndexedBackfill, IndexedBackfillTransactions, BACKFILL_ROWS},
    model::{digest, sealed_versioned, signed, Certification, Generation, Phase, ROOT_ID},
    root_store::{store_error, ActiveGeneration, TransactionError},
    sharded_capacity::{DayDirectory, SHARDS},
    sharded_generation::{self as keys, ShardRoot, ShardedGeneration, VERSION},
    CaptureError,
};
use crate::{
    allocated_project_rules::projection_matched,
    measured_index_backfill_rules::{
        measured_index_backfill_committed, measured_index_backfill_creation,
        measured_index_backfill_cursor, measured_index_backfill_epoch,
        measured_index_backfill_page, measured_index_backfill_predecessor_input,
        measured_index_handoff, measured_index_same_certification_header, IndexedBackfillCreation,
        IndexedBackfillCursor, IndexedBackfillPage, IndexedHandoff, IndexedPredecessor,
    },
    measured_index_generation_rules::{IndexedCertificate, IndexedGenerationEvidence},
    measured_index_root_rules::measured_index_root_exists,
    measured_index_writer_rules::measured_index_write_increment,
    usage_outbox_rules::same_outbox_text,
};
use mongodb::{bson::doc, ClientSession};

impl<T: IndexedBackfillTransactions> IndexedBackfill<'_, T> {
    // formal: core — Validate the actual predecessor option before the transaction and require a confirmed commit. | measured_index_backfill_rules::measured_index_backfill_predecessor_input
    pub async fn begin_current(
        &self,
        expected_predecessor: Option<&str>,
    ) -> Result<(), CaptureError> {
        if !measured_index_backfill_predecessor_input(expected_predecessor) {
            return Err(CaptureError::Corrupt);
        }
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        self.transactions
            .start(&mut session)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        if let Err(error) = self.begin_sharded(expected_predecessor, &mut session).await {
            self.transactions.abort(&mut session).await;
            return Err(store_error(error));
        }
        measured_index_backfill_committed(self.transactions.commit(&mut session).await, ())
            .ok_or(CaptureError::Unavailable)
    }

    // formal: core — Follow the original predecessor selection and ordered creation writes on the same session. | measured_index_backfill_rules::measured_index_backfill_creation
    async fn begin_sharded(
        &self,
        expected_predecessor: Option<&str>,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let envelope = self
            .writer
            .reader
            .roots
            .manifests
            .find_one(doc! {"_id": ROOT_ID})
            .session(&mut *session)
            .await?;
        let retained = if measured_index_root_exists(envelope.as_ref()) {
            Some(
                self.writer
                    .reader
                    .roots
                    .active_generation(session, false)
                    .await?,
            )
        } else {
            None
        };
        let evidence = match &retained {
            None => IndexedPredecessor::Missing,
            Some(ActiveGeneration::Sharded(root)) => IndexedPredecessor::Sharded {
                retained: root.predecessor_sha256.as_deref(),
            },
            Some(ActiveGeneration::Legacy(root)) => IndexedPredecessor::Legacy {
                ready: root.phase == Phase::Ready,
            },
        };
        let predecessor = match measured_index_handoff(expected_predecessor, evidence) {
            IndexedHandoff::Noop => return Ok(()),
            IndexedHandoff::Unavailable => return Err(CaptureError::Unavailable.into()),
            IndexedHandoff::StartFirst => None,
            IndexedHandoff::CheckLegacy => {
                let Some(ActiveGeneration::Legacy(root)) = retained else {
                    return Err(CaptureError::Unavailable.into());
                };
                if !same_outbox_text(Some(digest(&root)?.as_str()), expected_predecessor) {
                    return Err(CaptureError::Unavailable.into());
                }
                Some(root)
            }
        };
        let number = measured_index_backfill_epoch(predecessor.as_ref().map(|p| p.generation))
            .ok_or(CaptureError::Unavailable)?;
        let root = ShardedGeneration::new(
            number,
            self.writer.reader.roots.writer_floor.to_owned(),
            expected_predecessor.map(str::to_owned),
        )?;
        let roots = &self.writer.reader.roots;
        for write in measured_index_backfill_creation(SHARDS, predecessor.is_some()) {
            match write {
                IndexedBackfillCreation::Shard(shard) => {
                    roots
                        .write_manifest(
                            &keys::shard_id(number, shard),
                            number,
                            VERSION,
                            None,
                            &ShardRoot::new(number, shard)?,
                            session,
                        )
                        .await?;
                }
                IndexedBackfillCreation::Calendar => {
                    roots
                        .write_manifest(
                            &keys::calendar_id(number),
                            number,
                            VERSION,
                            None,
                            &DayDirectory::default(),
                            session,
                        )
                        .await?;
                }
                IndexedBackfillCreation::PublishFirst => {
                    roots
                        .write_manifest(ROOT_ID, number, VERSION, None, &root, session)
                        .await?;
                }
                IndexedBackfillCreation::Handoff => {
                    let previous = predecessor.as_ref().ok_or(CaptureError::Unavailable)?;
                    self.handoff(previous, &root, session).await?;
                }
            }
        }
        Ok(())
    }

    // formal: core — Store the predecessor only after replacing exactly one retained root on the same session. | allocated_project_rules::projection_matched
    async fn handoff(
        &self,
        predecessor: &Generation,
        root: &ShardedGeneration,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let previous = digest(predecessor)?;
        // Any in-flight legacy append must write this same exact authority. A
        // committed handoff fences it before the new original scan can start.
        let replaced = self
            .writer
            .reader
            .roots
            .manifests
            .replace_one(
                doc! {"_id": ROOT_ID, "generation": signed(predecessor.generation)?,
                "schema_version": 1_i64, "payload_sha256": previous},
                sealed_versioned(ROOT_ID, root.generation, VERSION, root)?,
            )
            .session(&mut *session)
            .await?;
        if !projection_matched(replaced.matched_count) {
            return Err(CaptureError::Unavailable.into());
        }
        self.writer
            .reader
            .roots
            .write_manifest(
                &keys::predecessor_id(root.generation),
                predecessor.generation,
                1,
                None,
                predecessor,
                session,
            )
            .await?;
        Ok(())
    }

    // formal: core — Use the actual stored cursor, phase and returned page before moving the sharded root. | measured_index_backfill_rules::measured_index_backfill_page
    pub(super) async fn advance_sharded(
        &self,
        mut root: ShardedGeneration,
        session: &mut ClientSession,
    ) -> Result<(u64, bool), TransactionError> {
        let ready = root.phase == Phase::Ready;
        if let IndexedBackfillPage::Done(count) =
            measured_index_backfill_page(root.backfilled_rows, ready, None)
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
            .sort(doc! {"_id": 1})
            .limit(BACKFILL_ROWS)
            .session(&mut *session)
            .await?;
        let mut sources = Vec::new();
        while let Some(source) = cursor.next(&mut *session).await.transpose()? {
            sources.push(source);
        }
        drop(cursor);
        if let IndexedBackfillPage::Done(count) =
            measured_index_backfill_page(root.backfilled_rows, ready, Some(sources.len()))
        {
            return Ok((count, true));
        }
        for source in sources {
            self.writer
                .append_sharded_row(&root, &source, true, session)
                .await?;
            root.cursor = Some(
                source
                    .get_str("_id")
                    .map_err(|_| CaptureError::Corrupt)?
                    .into(),
            );
            root.backfilled_rows = measured_index_write_increment(root.backfilled_rows)
                .ok_or(CaptureError::Unavailable)?;
        }
        self.publish_sharded(&mut root, &previous, session).await?;
        Ok((root.backfilled_rows, false))
    }

    // formal: core — Require the exact reread header and a confirmed commit before returning the certificate. | measured_index_backfill_rules::measured_index_same_certification_header
    pub(super) async fn finish_sharded(
        &self,
        root: ShardedGeneration,
        certification: Certification,
    ) -> Result<Certification, CaptureError> {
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
            let mut current = match self
                .writer
                .reader
                .roots
                .active_generation(&mut session, false)
                .await?
            {
                ActiveGeneration::Sharded(current) => current,
                ActiveGeneration::Legacy(_) => return Err(CaptureError::Unavailable.into()),
            };
            let checked = IndexedGenerationEvidence {
                generation: root.generation,
                revision: root.revision,
                writer_floor: &root.writer_floor_sha256,
                predecessor: root.predecessor_sha256.as_deref(),
                cursor: root.cursor.as_deref(),
                backfilled: root.backfilled_rows,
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
                predecessor: current.predecessor_sha256.as_deref(),
                cursor: current.cursor.as_deref(),
                backfilled: current.backfilled_rows,
                ready: current.phase == Phase::Ready,
                certification: current.certification.as_ref().map(|certificate| {
                    IndexedCertificate {
                        rows: certificate.original_rows,
                        digest: &certificate.ordered_sha256,
                    }
                }),
            };
            if !measured_index_same_certification_header(&checked, &retained) {
                return Err(CaptureError::Unavailable.into());
            }
            current.phase = Phase::Ready;
            current.certification = Some(certification.clone());
            self.publish_sharded(&mut current, &previous, &mut session)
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

    // formal: core — Advance the retained root revision once before the guarded same-session write. | measured_index_writer_rules::measured_index_write_increment
    async fn publish_sharded(
        &self,
        root: &mut ShardedGeneration,
        previous: &str,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        root.revision =
            measured_index_write_increment(root.revision).ok_or(CaptureError::Unavailable)?;
        root.validate()?;
        self.writer
            .reader
            .roots
            .write_manifest(
                ROOT_ID,
                root.generation,
                VERSION,
                Some(previous),
                root,
                session,
            )
            .await?;
        Ok(())
    }
}
