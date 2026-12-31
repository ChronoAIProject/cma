//! Bounded background publication of closed, retained allocated minutes.
use super::*;
use crate::store::{
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use cma_usage::completeness_prefix::{
    closed_minute, closes_retirement, completed_capture_end, multipart_predecessor,
    projected_frontier, CaptureLink, ClosedMinute, CompletedCapture, ProjectedFrontier,
    RetirementEvidence,
};
use futures_util::TryStreamExt;

fn fence_key(namespace: &str, stream: &str) -> Document {
    doc! {"usage_completeness_source_v1":format!("{}/{}",hash(namespace.as_bytes()),stream)}
}

fn progress_key(namespace: &str, stream: &str) -> Document {
    doc! {"usage_completeness_progress_v1":format!("{}/{}",hash(namespace.as_bytes()),stream)}
}

impl CaptureStore {
    /// The same document is modified by capture, projection, and completeness
    /// publication. The snapshot cannot silently admit a racing source revision.
    pub(in crate::store::sandbox_usage_export) async fn fence_completeness_source(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        if !self.completeness_enabled() {
            return Ok(());
        }
        self.collection(INVENTORY).update_one(doc! {"_id":fence_key(&stream.namespace,&stream.id)},doc! {
            "$inc":{"generation":1_i64},"$set":{"document_schema_version":1_i64,"source_revision":number(stream.last_revision).map_err(Domain)?,
                "projected_revision":stream.projected_revision.map(number).transpose().map_err(Domain)?,"sequence":number(stream.sequence).map_err(Domain)?}
        }).upsert(true).session(&mut *session).await.map_err(Driver)?;
        Ok(())
    }

    pub(crate) async fn completeness_source_page(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        if !self.completeness_enabled() {
            return Ok(vec![]);
        }
        let mut rows = self
            .collection(STREAMS)
            .find(doc! {"namespace":&self.config.namespace,"_id":{"$gt":after}})
            .sort(doc! {"_id":1})
            .projection(doc! {"_id":1})
            .limit(32)
            .await
            .map_err(unavailable)?;
        let mut ids = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            ids.push(row.get_str("_id").map_err(|_| corrupt())?.to_owned());
        }
        Ok(ids)
    }

    pub(crate) async fn backfill_completeness(
        &self,
        stream_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        if !self.completeness_enabled() {
            return Ok(false);
        }
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self.backfill_in(&mut session, stream_id).await;
        match result {
            Ok(changed) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(changed),
                CommitOutcome::Retry(_) => Err(SandboxStoreError::Conflict),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            },
            Err(error) => {
                let _ = session.abort_guarded().await;
                match error {
                    TransactionEventError::Domain(error) => Err(error),
                    TransactionEventError::Driver(error) => Err(unavailable(error)),
                }
            }
        }
    }

    async fn backfill_in(
        &self,
        session: &mut ClientSession,
        stream_id: &str,
    ) -> Result<bool, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let Some(row) = self
            .collection(STREAMS)
            .find_one(doc! {"_id":stream_id,"namespace":&self.config.namespace})
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(false);
        };
        let stream = Stream::read(&row).map_err(Domain)?;
        let (projected_revision, caught_up, projected_through) = match projected_frontier(
            stream.projected_revision,
            stream.last_revision,
            stream.sequence,
        ) {
            ProjectedFrontier::Wait => return Ok(false),
            ProjectedFrontier::Invalid => return Err(Domain(corrupt())),
            ProjectedFrontier::AtHead(revision) => (revision, true, stream.last_ended_at),
            ProjectedFrontier::ReadCapture(projected_revision) => {
                let projected = self.collection(CAPTURES).find_one(doc! {
                "stream_id": &stream.id, "revision": number(projected_revision).map_err(Domain)?,
                "complete": true,
            }).session(&mut *session).await.map_err(Driver)?.ok_or_else(|| Domain(corrupt()))?;
                let capture = super::super::read_capture(&projected).map_err(Domain)?;
                let source = &capture.source;
                let through = completed_capture_end(
                    CompletedCapture {
                        link: CaptureLink {
                            stream: &capture.stream_id,
                            owner: source.owner.as_str(),
                            sandbox: source.sandbox_id.as_str(),
                            revision: source.revision,
                        },
                        start: source.started_at,
                        end: source.ended_at,
                        next_second: projected
                            .get_i64("next_second")
                            .ok()
                            .and_then(|value| value.try_into().ok()),
                        complete: projected.get_bool("complete").ok() == Some(true),
                        held: projected.contains_key("projection_hold"),
                        gap: capture.source_gap,
                    },
                    CaptureLink {
                        stream: &stream.id,
                        owner: &stream.owner,
                        sandbox: &stream.sandbox_id,
                        revision: projected_revision,
                    },
                    (stream.capture_start, stream.last_ended_at),
                )
                .ok_or_else(|| Domain(corrupt()))?;
                (projected_revision, false, through)
            }
        };
        let progress_id = progress_key(&stream.namespace, &stream.id);
        let progress = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":&progress_id})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let cursor = match progress.as_ref() {
            Some(row) => u64::try_from(row.get_i64("next_minute").map_err(|_| Domain(corrupt()))?)
                .map_err(|_| Domain(corrupt()))?,
            None => stream.capture_start / 60 * 60,
        };
        let prefer_retry = progress
            .as_ref()
            .and_then(|row| row.get_bool("retry_turn").ok())
            .unwrap_or(false);
        let retry = self.due_allocated_retry(session, &stream.id).await?;
        let retrying =
            retry.is_some() && (prefer_retry || cursor.saturating_add(60) > projected_through);
        let minute = if retrying {
            retry.ok_or_else(|| Domain(corrupt()))?
        } else {
            cursor
        };
        let scope_start = minute.max(stream.capture_start);
        let (scope_end, minute_end) = match closed_minute(
            minute,
            stream.capture_start,
            projected_through,
            caught_up,
        ) {
            ClosedMinute::Invalid => return Err(Domain(corrupt())),
            ClosedMinute::Wait => return Ok(false),
            ClosedMinute::Full { end } => (end, end),
            ClosedMinute::CheckRetirement { end, next_minute } => {
                let terminal = self.collection(CAPTURES).find_one(doc! {
                    "stream_id": &stream.id, "revision": number(stream.last_revision).map_err(Domain)?,
                }).session(&mut *session).await.map_err(Driver)?.ok_or_else(|| Domain(corrupt()))?;
                let capture = super::super::read_capture(&terminal).map_err(Domain)?;
                let source = &capture.source;
                if !closes_retirement(
                    RetirementEvidence {
                        complete: terminal.get_bool("complete").ok(),
                        projection_hold: terminal.contains_key("projection_hold"),
                        source_gap: capture.source_gap,
                        ended_at: source.ended_at,
                        status: source.status.as_str(),
                        terminated: matches!(
                            source.kind,
                            layer2_core::sandbox_usage::UsageEventKind::Terminated
                        ),
                        running: source.next_allocation.running,
                        disk_gib: source.next_allocation.disk_gib,
                    },
                    end,
                ) {
                    return Ok(false);
                }
                (end, next_minute)
            }
        };
        if !caught_up
            && self
                .collection(CAPTURES)
                .find_one(doc! {
                    "stream_id": &stream.id,
                    "revision": {"$gt": number(projected_revision).map_err(Domain)?},
                    "record.source.started_at": {"$lt": number(scope_end).map_err(Domain)?},
                })
                .projection(doc! {"_id": 1})
                .max_time(std::time::Duration::from_secs(2))
                .session(&mut *session)
                .await
                .map_err(Driver)?
                .is_some()
        {
            return Ok(false);
        }
        let Some(position) = self
            .allocated_prefix_position(session, &stream, projected_revision)
            .await?
        else {
            return Ok(false);
        };
        let prefix = ProjectedPrefix {
            revision: projected_revision,
            through: projected_through,
            position,
        };
        // This write serializes with both source writers, including initial fence
        // installation on a stream captured before the flag was enabled.
        self.fence_completeness_source(session, &stream).await?;
        let outcome =
            if scope_start >= scope_end || (scope_start > minute && !stream.complete_lifecycle) {
                MinuteOutcome::Held("unproved_scope_start")
            } else {
                match self
                    .allocated_statement(session, &stream, minute, scope_start..scope_end, &prefix)
                    .await?
                {
                    AllocatedBuild::Ready(statement) => {
                        self.stage_statement(session, &stream.id, minute, *statement)
                            .await?
                    }
                    AllocatedBuild::Retry(reason) => MinuteOutcome::Retry(reason),
                    AllocatedBuild::Held(reason) => MinuteOutcome::Held(reason),
                }
            };
        self.record_outcome(session, &stream.id, minute, Basis::Allocated, outcome)
            .await?;
        let next = if retrying { cursor } else { minute_end };
        self.collection(INVENTORY)
            .replace_one(
                doc! {"_id":&progress_id},
                doc! {"_id":progress_id,"document_schema_version":1_i64,"next_minute":number(next).map_err(Domain)?,"retry_turn":!retrying},
            )
            .upsert(progress.is_none())
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        Ok(true)
    }

    async fn allocated_prefix_position(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
        revision: u64,
    ) -> Result<Option<Position>, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let mut sequence = stream.sequence;
        let mut digest = stream
            .previous_digest
            .clone()
            .ok_or_else(|| Domain(corrupt()))?;
        if revision < stream.last_revision {
            let Some(row) = self
                .collection(CAPTURES)
                .find_one(doc! {
                    "stream_id": &stream.id, "revision": number(revision + 1).map_err(Domain)?,
                })
                .session(&mut *session)
                .await
                .map_err(Driver)?
            else {
                return Ok(None);
            };
            let pending = super::super::read_capture(&row).map_err(Domain)?;
            if pending.previous_revision != Some(revision) {
                return Ok(None);
            }
            // A multipart capture can append its first part before advancing the projected revision.
            if let Some(first) = self.collection(OUTBOX).find_one(doc! {
                "stream_id": &stream.id, "source_id": pending.source.transaction_id(), "part": 0_i64,
            }).session(&mut *session).await.map_err(Driver)? {
                let first = FrozenUsageEvent::read(&first).map_err(|_| Domain(corrupt()))?;
                sequence = first.sequence.checked_sub(1).filter(|value| *value >= 2)
                    .ok_or_else(|| Domain(corrupt()))?;
                let previous = self.collection(OUTBOX).find_one(doc! {
                    "stream_id": &stream.id, "sequence": number(sequence).map_err(Domain)?,
                }).session(&mut *session).await.map_err(Driver)?.ok_or_else(|| Domain(corrupt()))?;
                let previous = FrozenUsageEvent::read(&previous).map_err(|_| Domain(corrupt()))?;
                let first_payload: Value = serde_json::from_slice(&first.payload).map_err(|_| Domain(corrupt()))?;
                if first.namespace != stream.namespace || previous.namespace != stream.namespace
                    || !multipart_predecessor(
                        stream.sequence, first.sequence, previous.sequence,
                        first_payload["previous_event_digest"].as_str(), &previous.digest,
                    )
                {
                    return Err(Domain(corrupt()));
                }
                digest = previous.digest;
            }
        }
        Ok(Some(Position {
            basis: Basis::Allocated,
            stream_id: stream.id.clone(),
            sequence: Number(sequence),
            digest,
        }))
    }
}
