//! Retained completeness statement assembly and publication.

use super::{outbox_id, CompletenessStorage, ProjectError, ProjectionTransaction};
use crate::{
    allocated_inventory::INVENTORY,
    allocated_outbox::FrozenUsageEvent,
    allocated_payload::billing_id,
    allocated_project::{read_capture, CAPTURES, OUTBOX, STREAMS},
    allocated_stream_records::{hash, number, Captured, Stream},
    completeness_contract::{
        Basis, Contribution, ContributionKind, Coverage, Dimension, FactRef, Interval,
        LifecycleSlice, Number, Owner, Position, Resource, Statement, MAX_ITEMS,
    },
    completeness_outcome_storage::{self as outcomes, OutcomeStoreError},
    completeness_publication_rules::*,
};
use cma_types::operation_keys::DeterministicKeyTree;
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Document},
    ClientSession,
};
use serde_json::Value;

mod backfill;

impl<T: ProjectionTransaction> CompletenessStorage<'_, T> {
    // formal: core — Execute the verified outcome plan in the existing MongoDB session. | cma_usage::completeness_outcomes::outcome_write
    pub async fn record_outcome(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        basis: Basis,
        outcome: MinuteOutcome,
    ) -> Result<(), ProjectError<T::FenceError>> {
        outcomes::record_outcome(
            self.io.collection(INVENTORY),
            session,
            &hash(self.namespace.as_bytes()),
            source,
            minute,
            basis,
            outcome,
        )
        .await
        .map_err(|error| match error {
            OutcomeStoreError::Corrupt => ProjectError::Corrupt,
            OutcomeStoreError::Driver(error) => ProjectError::Driver(error),
        })
    }

    // formal: core — Read and decode the first due retry in the existing MongoDB session. | cma_usage::retry_keys::decoded_minute
    async fn due_allocated_retry(
        &self,
        session: &mut ClientSession,
        source: &str,
    ) -> Result<Option<u64>, ProjectError<T::FenceError>> {
        outcomes::due_allocated_retry(
            self.io.collection(INVENTORY),
            session,
            &hash(self.namespace.as_bytes()),
            source,
        )
        .await
        .map_err(|error| match error {
            OutcomeStoreError::Corrupt => ProjectError::Corrupt,
            OutcomeStoreError::Driver(error) => ProjectError::Driver(error),
        })
    }
}

// formal: core — Keep the existing digest and textual coordinates in the BSON head key. | allocated_stream_rules::allocated_digest_hex
fn key(namespace: &str, stream: &str, minute: u64, basis: Basis) -> Document {
    doc! {"usage_completeness_head_v1":format!("{}/{}/{minute:016x}/{basis:?}", hash(namespace.as_bytes()), stream)}
}

// formal: core — Use the original deterministic namespace, source and revision for the statement ID. | allocated_payload_rules::billing_uuid_value
fn statement_id(namespace: &str, source: &str, minute: u64, basis: Basis, revision: u64) -> String {
    let identity = DeterministicKeyTree::new(source, namespace, revision);
    billing_id(
        &identity,
        "completeness-statement",
        &format!("{basis:?}/{minute}"),
    )
}

// formal: core — Convert signed-limited milliseconds into the original wire newtype. | completeness_publication_rules::completeness_millisecond
fn millis<E>(seconds: u64) -> Result<Number, ProjectError<E>> {
    completeness_millisecond(seconds)
        .map(Number)
        .ok_or(ProjectError::Corrupt)
}

// formal: core — Read the retained JSON array and select the first matching actual bucket. | completeness_publication_rules::completeness_fact_bucket
fn event_fact<E>(event: &Value, minute: Number) -> Result<&Value, ProjectError<E>> {
    let minute = minute.0.to_string();
    let facts = event["facts"].as_array().ok_or(ProjectError::Corrupt)?;
    let buckets: Vec<_> = facts
        .iter()
        .map(|fact| fact["bucket_start_ms"].as_str())
        .collect();
    let index = completeness_fact_bucket(&buckets, &minute).ok_or(ProjectError::Corrupt)?;
    Ok(&facts[index])
}

// formal: core — Render the exact selected observed resource and generation. | completeness_publication_rules::completeness_resource
fn resource(capture: &Captured, dimension: Dimension) -> Option<Resource> {
    let fields = CompletenessBindings {
        compute: capture.resource.runtime_id.as_deref(),
        compute_generation: capture.resource.runtime_generation,
        home: capture.resource.home_id.as_deref(),
        home_generation: capture.resource.home_generation.as_deref(),
    };
    match completeness_resource(
        dimension,
        capture.source.allocation.running,
        capture.source.allocation.disk_gib,
        &fields,
    ) {
        CompletenessResource::Compute { id, generation } => Some(Resource {
            id: id.into(),
            generation: generation.to_string(),
        }),
        CompletenessResource::Home { id, generation } => Some(Resource {
            id: id.into(),
            generation: generation.into(),
        }),
        CompletenessResource::None => None,
    }
}

// formal: core — Read the exact dimension and basis fields before applying the coverage rule. | completeness_publication_rules::completeness_quantity_coordinate | completeness_publication_rules::completeness_coverage
fn coverage<E>(
    fact: &Value,
    dimension: Dimension,
    basis: Basis,
) -> Result<Coverage, ProjectError<E>> {
    let (dimension, quantity) = completeness_quantity_coordinate(basis, dimension);
    completeness_coverage(
        fact["coverage"][dimension]["quality"].as_str(),
        fact["quantities"][quantity].as_str(),
    )
    .ok_or(ProjectError::Corrupt)
}

enum AllocatedBuild {
    Ready(Box<Statement>),
    Retry(&'static str),
    Held(&'static str),
}

struct ProjectedPrefix {
    revision: u64,
    through: u64,
    position: Position,
}

pub type MinuteOutcome = crate::completeness_outcomes::Outcome<'static>;

impl<T: ProjectionTransaction> CompletenessStorage<'_, T> {
    // formal: core — Use the exact snapshot interval, prefix position and retained fact for each lifecycle segment. | completeness_publication_rules::completeness_lifecycle_segment | completeness_publication_rules::completeness_fact_extent
    async fn allocated_statement(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
        minute: u64,
        scope: std::ops::Range<u64>,
        prefix: &ProjectedPrefix,
    ) -> Result<AllocatedBuild, ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        let revision = prefix.revision;
        let projected_through = prefix.through;
        let std::ops::Range {
            start: scope_start,
            end: scope_end,
        } = scope;
        if !completeness_projection_through(projected_through, scope_end) {
            return Ok(AllocatedBuild::Retry("projection_incomplete"));
        }
        let mut rows = self.io.collection(CAPTURES).find(doc! {"stream_id":&stream.id,
            "record.source.started_at":{"$lt":number(scope_end).map_err(|_| Corrupt)?},"record.source.ended_at":{"$gt":number(scope_start).map_err(|_| Corrupt)?},
            "$expr":{"$ne":["$record.source.started_at","$record.source.ended_at"]},
            "revision":{"$lte":number(revision).map_err(|_| Corrupt)?}}).sort(doc! {"revision":1}).limit(MAX_ITEMS as i64+1).session(&mut *session).await.map_err(Driver)?;
        let mut timeline = Vec::new();
        let mut facts = Vec::new();
        let mut contributions = Vec::new();
        let mut cursor = scope_start;
        while let Some(row) = rows.next(&mut *session).await.transpose().map_err(Driver)? {
            if !completeness_capture_capacity(timeline.len()) {
                return Ok(AllocatedBuild::Held("capture_item_bound"));
            }
            let capture = read_capture(&row).map_err(|_| Corrupt)?;
            let source = &capture.source;
            let (start, end) = match completeness_lifecycle_segment(
                &LifecycleClaim {
                    stream: &stream.id,
                    owner: &stream.owner,
                    sandbox: &stream.sandbox_id,
                    start: scope_start,
                    end: scope_end,
                    cursor,
                },
                &LifecycleCapture {
                    stream: &capture.stream_id,
                    owner: source.owner.as_str(),
                    sandbox: source.sandbox_id.as_str(),
                    source_gap: capture.source_gap,
                    projection_hold: row.contains_key("projection_hold"),
                    start: source.started_at,
                    end: source.ended_at,
                    next_second: row.get_i64("next_second").ok(),
                },
            ) {
                LifecycleSegment::Include { start, end } => (start, end),
                LifecycleSegment::Corrupt => return Err(Corrupt),
                LifecycleSegment::Retry => {
                    return Ok(AllocatedBuild::Retry(
                        "lifecycle_gap_or_projection_incomplete",
                    ))
                }
            };
            let part = completeness_fact_part(minute, source.started_at).ok_or(Corrupt)?;
            let Some(event) = self.io.collection(OUTBOX).find_one(doc! {"stream_id":&stream.id,"source_id":source.transaction_id(),"part":number(part).map_err(|_| Corrupt)?})
                .session(&mut *session).await.map_err(Driver)? else {
                    return Ok(AllocatedBuild::Retry("projected_event_missing"));
                };
            let event = FrozenUsageEvent::read(&event).map_err(|_| Corrupt)?;
            if !completeness_projection_through(prefix.position.sequence.0, event.sequence) {
                return Ok(AllocatedBuild::Retry("projected_position_incomplete"));
            }
            let value: Value = serde_json::from_slice(&event.payload).map_err(|_| Corrupt)?;
            let interval = Interval {
                start_ms: millis(start)?,
                end_ms: millis(end)?,
            };
            let fact = event_fact(&value, millis(minute)?)?;
            match completeness_fact_extent(
                fact["start_ms"].as_str(),
                fact["end_ms"].as_str(),
                &interval.start_ms.0.to_string(),
                &interval.end_ms.0.to_string(),
            ) {
                FactExtent::Exact => {}
                FactExtent::Retry => return Ok(AllocatedBuild::Retry("lifecycle_fact_extent")),
                FactExtent::Corrupt => return Err(Corrupt),
            }
            let reference = FactRef {
                stream_id: event.stream_id.clone(),
                fact_id: fact["fact_id"].as_str().ok_or(Corrupt)?.into(),
                event_id: event.event_id.clone(),
                event_digest: event.digest.clone(),
                evidence_revision: Number(
                    fact["evidence_revision"]
                        .as_str()
                        .ok_or(Corrupt)?
                        .parse()
                        .map_err(|_| Corrupt)?,
                ),
            };
            let compute = resource(&capture, Dimension::Cpu);
            let home = resource(&capture, Dimension::Disk);
            if !completeness_resources_present(
                source.allocation.running,
                source.allocation.disk_gib,
                compute.as_ref(),
                home.as_ref(),
            ) {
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
                        coverage: coverage(fact, dimension, Basis::Allocated)?,
                    });
                }
            }
            let source_digest = row
                .get_str("source_digest")
                .map_err(|_| Corrupt)?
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
        if !completeness_projection_extent(cursor, scope_end) {
            return Ok(AllocatedBuild::Retry("lifecycle_extent_incomplete"));
        }
        let (start_boundary, end_boundary) =
            completeness_statement_boundaries(minute, scope_start, scope_end).ok_or(Corrupt)?;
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
            minute_start_ms: millis(minute)?,
            scope: Interval {
                start_ms: millis(scope_start)?,
                end_ms: millis(scope_end)?,
            },
            start_boundary,
            end_boundary,
            capture_revision: Number(revision),
            projected_revision: Number(revision),
            capture_through_ms: millis(projected_through)?,
            measured_mapping_revision: None,
            producer_hold: None,
            positions: vec![prefix.position.clone()],
            timeline,
            facts,
            contributions,
        };
        statement.validate().map_err(|_| Corrupt)?;
        Ok(AllocatedBuild::Ready(Box::new(statement)))
    }

    // formal: core — Verify the retained MongoDB canonical bytes before decoding the statement. | completeness_publication_rules::completeness_retained_digest
    pub async fn retained_statement(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        basis: Basis,
    ) -> Result<Option<Statement>, ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        let Some(row) = self
            .io
            .collection(INVENTORY)
            .find_one(doc! {"_id":key(self.namespace,source,minute,basis)})
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(None);
        };
        let bytes = row.get_binary_generic("canonical").map_err(|_| Corrupt)?;
        if !completeness_retained_digest(row.get_str("digest").ok(), &hash(bytes)) {
            return Err(Corrupt);
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| Corrupt)?;
        let statement = Statement::from_value(value).map_err(|_| Corrupt)?;
        Ok(Some(statement))
    }

    // formal: core — Compare the actual retained head, bind its predecessor and stage the exact canonical bytes in the original session. | completeness_publication_rules::completeness_stage_head | completeness_publication_rules::completeness_stage_size
    pub async fn stage_statement(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        mut statement: Statement,
    ) -> Result<MinuteOutcome, ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        let head_id = key(
            &statement.producer_namespace,
            source,
            minute,
            statement.basis,
        );
        let rows = self.io.collection(INVENTORY);
        let previous = rows
            .find_one(doc! {"_id":&head_id})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let mut comparable = serde_json::to_value(&statement).map_err(|_| Corrupt)?;
        let object = comparable.as_object_mut().ok_or(Corrupt)?;
        for key in completeness_semantic_fields() {
            object.remove(key);
        }
        let semantic = hash(&serde_json_canonicalizer::to_vec(&comparable).map_err(|_| Corrupt)?);
        let head = previous.as_ref().map(|row| PreviousCompleteness {
            semantic: row.get_str("semantic").ok(),
            revision: row.get_i64("revision").ok(),
            digest: row.get_str("digest").ok(),
        });
        let insert_head = match completeness_stage_head(head, &semantic) {
            CompletenessStage::Same => return Ok(MinuteOutcome::Staged),
            CompletenessStage::Corrupt => return Err(Corrupt),
            CompletenessStage::Write {
                revision,
                previous_digest,
                insert_head,
            } => {
                statement.revision = Number(revision);
                statement.previous_statement_digest = previous_digest.map(str::to_owned);
                insert_head
            }
        };
        statement.statement_id = statement_id(
            &statement.producer_namespace,
            source,
            minute,
            statement.basis,
            statement.revision.0,
        );
        statement.validate().map_err(|_| Corrupt)?;
        let bytes = serde_json_canonicalizer::to_vec(&statement).map_err(|_| Corrupt)?;
        if !completeness_stage_size(bytes.len()) {
            return Ok(MinuteOutcome::Held("statement_size_bound"));
        }
        let digest = hash(&bytes);
        let canonical = Binary {
            subtype: BinarySubtype::Generic,
            bytes,
        };
        rows.insert_one(doc! {"_id":outbox_id(&statement.producer_namespace,&statement.statement_id),"document_schema_version":1_i64,"canonical":&canonical,"digest":&digest,"status":"pending","generation":0_i64})
            .session(&mut *session).await.map_err(Driver)?;
        rows.replace_one(doc! {"_id":&head_id},doc! {"_id":head_id,"document_schema_version":1_i64,"canonical":canonical,"digest":digest,"semantic":semantic,"revision":number(statement.revision.0).map_err(|_| Corrupt)?})
            .upsert(insert_head).session(&mut *session).await.map_err(Driver)?;
        Ok(MinuteOutcome::Staged)
    }
}
