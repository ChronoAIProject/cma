//! Stage declared minute completeness with the exact lifecycle projection transaction.
use super::{
    records::{hash, number, Stream},
    *,
};
use crate::store::sandbox_events::TransactionEventError;
use cma_usage::completeness_contract::{
    Basis, Boundary, Contribution, ContributionKind, Dimension, Interval, LifecycleSlice, Number,
    Owner, Position, Statement, MAX_ITEMS,
};
use cma_usage::usage_export::completeness::{
    coverage, event_fact, fact_reference, field, head_id, millis, outbox_id, plan_publication,
    read_retained, resource, statement_id, Publication,
};
use mongodb::ClientSession;
use serde_json::Value;

mod backfill;
mod delivery;
mod outcome;
pub(super) use cma_usage::usage_export::completeness::MinuteOutcome;
pub(crate) use delivery::{CompletenessAttempt, CompletenessResult};

enum AllocatedBuild {
    Ready(Box<Statement>),
    Retry(&'static str),
    Held(&'static str),
}

impl CaptureStore {
    pub(crate) fn completeness_enabled(&self) -> bool {
        self.config.completeness_enabled
    }

    async fn allocated_statement(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
        minute: u64,
        scope_start: u64,
        scope_end: u64,
    ) -> Result<AllocatedBuild, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let revision = stream.last_revision;
        let projected_through = stream.last_ended_at;
        if projected_through < scope_end {
            return Ok(AllocatedBuild::Retry("projection_incomplete"));
        }
        let mut rows = self.collection(CAPTURES).find(doc! {"stream_id":&stream.id,
            "record.source.started_at":{"$lt":number(scope_end).map_err(Domain)?},"record.source.ended_at":{"$gt":number(scope_start).map_err(Domain)?},
            "revision":{"$lte":number(revision).map_err(Domain)?}}).sort(doc! {"revision":1}).limit(MAX_ITEMS as i64+1).session(&mut *session).await.map_err(Driver)?;
        let mut timeline = Vec::new();
        let mut facts = Vec::new();
        let mut contributions = Vec::new();
        let mut cursor = scope_start;
        while let Some(row) = rows.next(&mut *session).await.transpose().map_err(Driver)? {
            if timeline.len() >= MAX_ITEMS {
                return Ok(AllocatedBuild::Held("capture_item_bound"));
            }
            let capture = super::project::read_capture(&row).map_err(Domain)?;
            let source = &capture.source;
            let start = source.started_at.max(scope_start);
            let end = source.ended_at.min(scope_end);
            if capture.source_gap
                || capture.stream_id != stream.id
                || source.owner.as_str() != stream.owner
                || source.sandbox_id.as_str() != stream.sandbox_id
                || start != cursor
                || end <= start
                || row.get_i64("next_second").map_err(|_| Domain(corrupt()))?
                    < number(end).map_err(Domain)?
            {
                return Ok(AllocatedBuild::Retry(
                    "lifecycle_gap_or_projection_incomplete",
                ));
            }
            let part = (minute / 60 - source.started_at / 60)
                / layer2_core::sandbox_usage_evidence::MAX_FACTS as u64;
            let Some(event) = self.collection(OUTBOX).find_one(doc! {"stream_id":&stream.id,"source_id":source.transaction_id(),"part":number(part).map_err(Domain)?})
                .session(&mut *session).await.map_err(Driver)? else {
                    return Ok(AllocatedBuild::Retry("projected_event_missing"));
                };
            let event = FrozenUsageEvent::read(&event)
                .map_err(evidence_error)
                .map_err(Domain)?;
            let value: Value =
                serde_json::from_slice(&event.payload).map_err(|_| Domain(corrupt()))?;
            let interval = Interval {
                start_ms: millis(start).map_err(evidence_error).map_err(Domain)?,
                end_ms: millis(end).map_err(evidence_error).map_err(Domain)?,
            };
            let fact = event_fact(
                &value,
                millis(minute).map_err(evidence_error).map_err(Domain)?,
            )
            .map_err(evidence_error)
            .map_err(Domain)?;
            if field(fact, "start_ms")
                .map_err(evidence_error)
                .map_err(Domain)?
                != interval.start_ms.0.to_string()
                || field(fact, "end_ms")
                    .map_err(evidence_error)
                    .map_err(Domain)?
                    != interval.end_ms.0.to_string()
            {
                return Ok(AllocatedBuild::Retry("lifecycle_fact_extent"));
            }
            let reference = fact_reference(&event, fact)
                .map_err(evidence_error)
                .map_err(Domain)?;
            let compute = resource(&capture, Dimension::Cpu);
            let home = resource(&capture, Dimension::Disk);
            if (source.allocation.running && compute.is_none())
                || (source.allocation.disk_gib > 0 && home.is_none())
            {
                return Ok(AllocatedBuild::Retry("resource_identity_missing"));
            }
            for dimension in [Dimension::Cpu, Dimension::Memory, Dimension::Disk] {
                if let Some(resource) = resource(&capture, dimension) {
                    contributions.push(Contribution {
                        dimension,
                        resource,
                        interval: interval.clone(),
                        kind: ContributionKind::Lifecycle,
                        binding_revisions: vec![],
                        facts: vec![reference.fact_id.clone()],
                        coverage: coverage(fact, dimension, Basis::Allocated)
                            .map_err(evidence_error)
                            .map_err(Domain)?,
                    });
                }
            }
            let source_digest = row
                .get_str("source_digest")
                .map_err(|_| Domain(corrupt()))?
                .to_owned();
            timeline.push(LifecycleSlice {
                interval,
                source_revision: Number(source.revision),
                source_digest,
                compute,
                home,
            });
            facts.push(reference);
            cursor = end;
        }
        if cursor != scope_end {
            return Ok(AllocatedBuild::Retry("lifecycle_extent_incomplete"));
        }
        facts.sort_by(|a, b| a.fact_id.cmp(&b.fact_id));
        let statement = Statement {
            schema_version: 1,
            statement_id: statement_id(&stream.namespace, &stream.id, minute, Basis::Allocated, 1),
            revision: Number(1),
            previous_statement_digest: None,
            producer_namespace: stream.namespace.clone(),
            sandbox_id: stream.sandbox_id.clone(),
            source_epoch: stream.source_epoch.clone(),
            owner: Owner {
                issuer: stream.owner_issuer.clone(),
                subject: stream.owner.clone(),
                kind: "unresolved".into(),
            },
            basis: Basis::Allocated,
            minute_start_ms: millis(minute).map_err(evidence_error).map_err(Domain)?,
            scope: Interval {
                start_ms: millis(scope_start)
                    .map_err(evidence_error)
                    .map_err(Domain)?,
                end_ms: millis(scope_end).map_err(evidence_error).map_err(Domain)?,
            },
            start_boundary: if scope_start == minute {
                Boundary::Minute
            } else {
                Boundary::Birth
            },
            end_boundary: if scope_end == minute + 60 {
                Boundary::Minute
            } else {
                Boundary::Retirement
            },
            capture_revision: Number(revision),
            projected_revision: Number(revision),
            capture_through_ms: millis(projected_through)
                .map_err(evidence_error)
                .map_err(Domain)?,
            measured_mapping_revision: None,
            producer_hold: None,
            positions: vec![Position {
                basis: Basis::Allocated,
                stream_id: stream.id.clone(),
                sequence: Number(stream.sequence),
                digest: stream
                    .previous_digest
                    .clone()
                    .ok_or_else(|| Domain(corrupt()))?,
            }],
            timeline,
            facts,
            contributions,
        };
        statement.validate().map_err(|_| Domain(corrupt()))?;
        Ok(AllocatedBuild::Ready(Box::new(statement)))
    }

    pub(super) async fn retained_statement(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        basis: Basis,
    ) -> Result<Option<Statement>, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let Some(row) = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":head_id(&self.config.namespace,source,minute,basis)})
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(None);
        };
        read_retained(&row)
            .map(Some)
            .map_err(evidence_error)
            .map_err(Domain)
    }

    pub(super) async fn stage_statement(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        statement: Statement,
    ) -> Result<MinuteOutcome, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let head_id = head_id(
            &statement.producer_namespace,
            source,
            minute,
            statement.basis,
        );
        let rows = self.collection(INVENTORY);
        let previous = rows
            .find_one(doc! {"_id":&head_id})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let publication = plan_publication(statement, source, minute, &head_id, previous.as_ref())
            .map_err(evidence_error)
            .map_err(Domain)?;
        match publication {
            Publication::Unchanged => {}
            Publication::Oversized => return Ok(MinuteOutcome::Held("statement_size_bound")),
            Publication::Write {
                outbox,
                head,
                insert_head,
            } => {
                rows.insert_one(outbox)
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                rows.replace_one(doc! {"_id":head_id}, head)
                    .upsert(insert_head)
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
            }
        }
        Ok(MinuteOutcome::Staged)
    }
}
