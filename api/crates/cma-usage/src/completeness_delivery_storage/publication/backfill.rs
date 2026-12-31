//! Bounded publication of closed minutes from the retained allocated prefix.
use super::*;
use crate::{
    completeness_backfill_rules::*,
    completeness_prefix::{
        closed_minute, closes_retirement, completed_capture_end, multipart_predecessor,
        projected_frontier, CaptureLink, ClosedMinute, CompletedCapture, ProjectedFrontier,
        RetirementEvidence,
    },
};
use futures_util::TryStreamExt;

// formal: core — Retain the original namespace digest and source fence key. | allocated_stream_rules::allocated_digest_hex
fn fence_key(namespace: &str, stream: &str) -> Document {
    doc! {"usage_completeness_source_v1":format!("{}/{}",hash(namespace.as_bytes()),stream)}
}

// formal: core — Retain the original namespace digest and progress key. | allocated_stream_rules::allocated_digest_hex
fn progress_key(namespace: &str, stream: &str) -> Document {
    doc! {"usage_completeness_progress_v1":format!("{}/{}",hash(namespace.as_bytes()),stream)}
}

impl<T: ProjectionTransaction> CompletenessStorage<'_, T> {
    /// The same document is modified by capture, projection, and completeness
    /// publication. The snapshot cannot silently admit a racing source revision.
    // formal: core — Fence the actual source by writing the verified signed coordinates in its existing session. | completeness_backfill_rules::backfill_fence_coordinates
    pub async fn fence_completeness_source(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
        enabled: bool,
    ) -> Result<(), ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        let Some(coordinates) = backfill_fence_coordinates(
            enabled,
            stream.last_revision,
            stream.projected_revision,
            stream.sequence,
        )
        .map_err(|_| Corrupt)?
        else {
            return Ok(());
        };
        self.io.collection(INVENTORY).update_one(doc! {"_id":fence_key(&stream.namespace,&stream.id)},doc! {
            "$inc":{"generation":1_i64},"$set":{"document_schema_version":1_i64,"source_revision":coordinates.source_revision,
                "projected_revision":coordinates.projected_revision,"sequence":coordinates.sequence}
        }).upsert(true).session(&mut *session).await.map_err(Driver)?;
        Ok(())
    }

    // formal: core — Query the original namespace, cursor and page limit. | completeness_backfill_rules::backfill_source_page
    pub async fn completeness_source_page(
        &self,
        enabled: bool,
        after: &str,
    ) -> Result<Vec<String>, ProjectError<T::FenceError>> {
        let Some((namespace, after, limit)) = backfill_source_page(enabled, self.namespace, after)
        else {
            return Ok(Vec::new());
        };
        let mut rows = self
            .io
            .collection(STREAMS)
            .find(doc! {"namespace":namespace,"_id":{"$gt":after}})
            .sort(doc! {"_id":1})
            .projection(doc! {"_id":1})
            .limit(limit)
            .await
            .map_err(ProjectError::Driver)?;
        let mut ids = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(ProjectError::Driver)? {
            ids.push(
                row.get_str("_id")
                    .map_err(|_| ProjectError::Corrupt)?
                    .to_owned(),
            );
        }
        Ok(ids)
    }

    // formal: core — Select and publish the verified closed prefix inside its guarded transaction. | completeness_prefix::closed_minute
    pub async fn backfill_completeness(
        &self,
        enabled: bool,
        stream_id: &str,
    ) -> Result<bool, ProjectError<T::FenceError>> {
        let Some(stream_id) = backfill_run(enabled, stream_id) else {
            return Ok(false);
        };
        self.transaction((self, stream_id), |(store, id), session| {
            Box::pin(store.backfill_in(session, id))
        })
        .await
    }

    // formal: core — Execute the verified cursor, prefix and retry decisions in the original MongoDB session. | completeness_prefix::closed_minute | completeness_backfill_rules::backfill_minute_choice
    async fn backfill_in(
        &self,
        session: &mut ClientSession,
        stream_id: &str,
    ) -> Result<bool, ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        let Some(row) = self
            .io
            .collection(STREAMS)
            .find_one(doc! {"_id":stream_id,"namespace":self.namespace})
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(false);
        };
        let stream = Stream::read(&row).map_err(|_| Corrupt)?;
        let (projected_revision, caught_up, projected_through) = match projected_frontier(
            stream.projected_revision,
            stream.last_revision,
            stream.sequence,
        ) {
            ProjectedFrontier::Wait => return Ok(false),
            ProjectedFrontier::Invalid => return Err(Corrupt),
            ProjectedFrontier::AtHead(revision) => (revision, true, stream.last_ended_at),
            ProjectedFrontier::ReadCapture(projected_revision) => {
                let projected = self.io.collection(CAPTURES).find_one(doc! {
                "stream_id": &stream.id, "revision": number(projected_revision).map_err(|_| Corrupt)?,
                "complete": true,
            }).session(&mut *session).await.map_err(Driver)?.ok_or(Corrupt)?;
                let capture = read_capture(&projected).map_err(|_| Corrupt)?;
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
                .ok_or(Corrupt)?;
                (projected_revision, false, through)
            }
        };
        let progress_id = progress_key(&stream.namespace, &stream.id);
        let progress = self
            .io
            .collection(INVENTORY)
            .find_one(doc! {"_id":&progress_id})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let cursor = backfill_cursor(
            progress.as_ref().map(|row| row.get_i64("next_minute").ok()),
            stream.capture_start,
        )
        .ok_or(Corrupt)?;
        let prefer_retry = progress
            .as_ref()
            .and_then(|row| row.get_bool("retry_turn").ok());
        let retry = self.due_allocated_retry(session, &stream.id).await?;
        let (minute, retrying) =
            backfill_minute_choice(cursor, retry, prefer_retry, projected_through);
        let (scope_end, minute_end) = match closed_minute(
            minute,
            stream.capture_start,
            projected_through,
            caught_up,
        ) {
            ClosedMinute::Invalid => return Err(Corrupt),
            ClosedMinute::Wait => return Ok(false),
            ClosedMinute::Full { end } => (end, end),
            ClosedMinute::CheckRetirement { end, next_minute } => {
                let terminal = self.io.collection(CAPTURES).find_one(doc! {
                    "stream_id": &stream.id, "revision": number(stream.last_revision).map_err(|_| Corrupt)?,
                }).session(&mut *session).await.map_err(Driver)?.ok_or(Corrupt)?;
                let capture = read_capture(&terminal).map_err(|_| Corrupt)?;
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
                            crate::sandbox_usage::UsageEventKind::Terminated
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
        if let Some((revision, end)) =
            backfill_overlap_read(caught_up, projected_revision, scope_end)
        {
            let overlapping = self
                .io
                .collection(CAPTURES)
                .find_one(doc! {
                    "stream_id": &stream.id,
                    "revision": {"$gt": number(revision).map_err(|_| Corrupt)?},
                    "record.source.started_at": {"$lt": number(end).map_err(|_| Corrupt)?},
                })
                .projection(doc! {"_id": 1})
                .max_time(std::time::Duration::from_secs(2))
                .session(&mut *session)
                .await
                .map_err(Driver)?;
            if !backfill_prefix_allowed(&overlapping) {
                return Ok(false);
            }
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
        self.fence_completeness_source(session, &stream, true)
            .await?;
        let (scope_start, held) = backfill_scope_start(
            minute,
            stream.capture_start,
            scope_end,
            stream.complete_lifecycle,
        );
        let outcome = if held {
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
        let (next, retry_turn) = backfill_progress(cursor, minute_end, retrying);
        self.io.collection(INVENTORY)
            .replace_one(
                doc! {"_id":&progress_id},
                doc! {"_id":progress_id,"document_schema_version":1_i64,"next_minute":number(next).map_err(|_| Corrupt)?,"retry_turn":retry_turn},
            )
            .upsert(progress.is_none())
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        Ok(true)
    }

    // formal: core — Keep the actual projected position and confirm the adjacent retained event inside the same MongoDB session. | completeness_prefix::multipart_predecessor
    async fn allocated_prefix_position(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
        revision: u64,
    ) -> Result<Option<Position>, ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        let mut sequence = stream.sequence;
        let mut digest = stream.previous_digest.clone().ok_or(Corrupt)?;
        if let Some(successor) = backfill_prefix_successor(revision, stream.last_revision) {
            let Some(row) = self
                .io
                .collection(CAPTURES)
                .find_one(doc! {
                    "stream_id": &stream.id, "revision": number(successor).map_err(|_| Corrupt)?,
                })
                .session(&mut *session)
                .await
                .map_err(Driver)?
            else {
                return Ok(None);
            };
            let pending = read_capture(&row).map_err(|_| Corrupt)?;
            if !backfill_pending_link(pending.previous_revision, revision) {
                return Ok(None);
            }
            // A multipart capture can append its first part before advancing the projected revision.
            if let Some(first) = self.io.collection(OUTBOX).find_one(doc! {
                "stream_id": &stream.id, "source_id": pending.source.transaction_id(), "part": 0_i64,
            }).session(&mut *session).await.map_err(Driver)? {
                let first = FrozenUsageEvent::read(&first).map_err(|_| Corrupt)?;
                sequence = backfill_previous_part(first.sequence)
                    .ok_or(Corrupt)?;
                let previous = self.io.collection(OUTBOX).find_one(doc! {
                    "stream_id": &stream.id, "sequence": number(sequence).map_err(|_| Corrupt)?,
                }).session(&mut *session).await.map_err(Driver)?.ok_or(Corrupt)?;
                let previous = FrozenUsageEvent::read(&previous).map_err(|_| Corrupt)?;
                let first_payload: Value = serde_json::from_slice(&first.payload).map_err(|_| Corrupt)?;
                if !completeness_prefix_namespace(&first.namespace, &previous.namespace, &stream.namespace)
                    || !multipart_predecessor(
                        stream.sequence, first.sequence, previous.sequence,
                        first_payload["previous_event_digest"].as_str(), &previous.digest,
                    )
                {
                    return Err(Corrupt);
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
