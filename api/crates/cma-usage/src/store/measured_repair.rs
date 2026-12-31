//! Retained measured usage repair, from exact request to fenced correction.

use crate::{
    allocated_inventory::INVENTORY,
    allocated_payload::billing_id,
    allocated_project::{ProjectError, ProjectionTransaction, EVIDENCE},
    allocated_project_rules::{projection_matched, ProjectCommit},
    allocated_stream_records::{decode, encode, hash},
    completeness_publication_rules::completeness_retained_digest,
    measured_export_keys as keys,
    measured_export_records::{MeasuredLease, MeasuredRecordError, MeasuredStream},
    measured_freeze::{MeasuredManifest, MeasuredPublication},
    measured_lease_storage::{self as lease, MeasuredClaimError},
    measured_prepare::MeasuredInput,
    measured_prepare_rules::MeasuredPrepareResource,
    measured_publication::{self, MeasuredPublicationContext, MeasuredPublicationError},
    measured_repair_rules::{
        measured_repair_admission, measured_repair_attempt, measured_repair_finish,
        measured_repair_predecessor, measured_repair_request_plan, measured_repair_scope,
        MeasuredRepairAttempt, MeasuredRepairManifest, MeasuredRepairRequestPlan,
        MeasuredRepairSource,
    },
    measured_transaction::{
        run_measured_transaction, MeasuredTransactionBodyError, MeasuredTransactionError,
    },
};
use cma_types::operation_keys::DeterministicKeyTree;
use mongodb::{bson::doc, error::Error as MongoError, ClientSession};
use serde::{Deserialize, Serialize};
use std::future::Future;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredRepair {
    pub source_stream: String,
    pub minute: u64,
    pub evidence_digest: String,
    pub predecessor_event: String,
}

type Publication = MeasuredPublication<MeasuredInput>;

pub struct MeasuredRepairContext<'a, E> {
    pub publication: MeasuredPublicationContext<'a, E>,
    pub member: Option<&'a str>,
}

pub enum MeasuredRepairError<E> {
    Unavailable,
    Corrupt,
    Conflict,
    AllocatedRecord,
    Record(MeasuredRecordError),
    Publication(MeasuredPublicationError<E>),
    Authority(E),
}

impl MeasuredRepair {
    // formal: core — Validate the exact repair command before hashing its original serialized record. | measured_repair_rules::measured_repair_admission
    fn key<E>(&self, namespace: &str) -> Result<String, MeasuredRepairError<E>> {
        if !measured_repair_admission(
            &self.source_stream,
            &self.predecessor_event,
            &self.evidence_digest,
            self.minute,
        ) {
            return Err(MeasuredRepairError::Corrupt);
        }
        let request = serde_json::to_vec(self).map_err(|_| MeasuredRepairError::Corrupt)?;
        Ok(format!(
            "{}{}",
            keys::prefix("repair", namespace),
            hash(&request)
        ))
    }
}

// formal: core — Use the original MongoDB claim, preview, fenced apply and release in their existing order. | measured_repair_rules::measured_repair_request_plan
pub async fn repair_measured<T, C, F>(
    io: &T,
    request: &MeasuredRepair,
    apply: bool,
    context: MeasuredRepairContext<'_, T::FenceError>,
    commit: C,
) -> Result<bool, MeasuredRepairError<T::FenceError>>
where
    T: ProjectionTransaction,
    C: Fn(ClientSession) -> F,
    F: Future<Output = Result<ProjectCommit<MongoError>, MeasuredTransactionError<T::FenceError>>>,
{
    use MeasuredRepairError::{AllocatedRecord, Authority, Conflict, Corrupt, Record, Unavailable};

    let namespace = context.publication.namespace;
    let key = request.key(namespace)?;
    let inventory = io.collection(INVENTORY);
    let completed = inventory
        .find_one(doc! {"_id": keys::id(&key), "complete": true})
        .await
        .map_err(|_| Unavailable)?
        .is_some();
    let plan = measured_repair_request_plan(completed, apply);
    let stream_key = match plan {
        MeasuredRepairRequestPlan::Complete => return Ok(true),
        _ => keys::stream(namespace, &request.source_stream),
    };
    if plan == MeasuredRepairRequestPlan::Preview {
        let row = inventory
            .find_one(doc! {"_id": keys::id(&stream_key)})
            .await
            .map_err(|_| Unavailable)?
            .ok_or(Corrupt)?;
        let stream = MeasuredStream::read(&row).map_err(Record)?;
        repair_publication(io, &stream, request).await?;
        return Ok(false);
    }
    let record = encode(request).map_err(|_| AllocatedRecord)?;
    inventory
        .update_one(
            doc! {"_id": keys::id(&key)},
            doc! {"$setOnInsert": {
                "document_schema_version": 1_i64, "record": record, "complete": false,
            }},
        )
        .upsert(true)
        .await
        .map_err(|_| Unavailable)?;
    let lease = lease::claim_measured(&inventory, namespace, &stream_key, context.member)
        .await
        .map_err(|error| match error {
            MeasuredClaimError::Unavailable => Unavailable,
            MeasuredClaimError::Corrupt => Corrupt,
            MeasuredClaimError::Record(error) => Record(error),
        })?
        .ok_or(Conflict)?;
    let work = async {
        let publication = repair_publication(io, &lease.stream, request).await?;
        run_measured_transaction(
            io,
            (io, &lease, &publication, key.as_str(), &context.publication),
            |&(io, lease, publication, key, context), session| {
                Box::pin(repair_in(io, session, lease, publication, key, context))
            },
            |session| {
                let commit = commit(session);
                async move {
                    commit.await.map_err(|error| match error {
                        MeasuredTransactionError::Domain(error) => {
                            MeasuredTransactionError::Domain(Authority(error))
                        }
                        MeasuredTransactionError::Unavailable => {
                            MeasuredTransactionError::Unavailable
                        }
                        MeasuredTransactionError::Conflict => MeasuredTransactionError::Conflict,
                    })
                }
            },
        )
        .await
        .map_err(|error| match error {
            MeasuredTransactionError::Domain(error) => error,
            MeasuredTransactionError::Unavailable => Unavailable,
            MeasuredTransactionError::Conflict => Conflict,
        })
    }
    .await;
    let release = lease::release_measured(&inventory, &lease)
        .await
        .map_err(|_| Unavailable);
    measured_repair_finish(work, release)
}

// formal: core — Route the actual MongoDB completion and hold rows before the fenced correction. | measured_repair_rules::measured_repair_attempt
async fn repair_in<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    lease: &MeasuredLease,
    publication: &Publication,
    key: &str,
    context: &MeasuredPublicationContext<'_, T::FenceError>,
) -> Result<bool, MeasuredTransactionBodyError<MeasuredRepairError<T::FenceError>>> {
    use MeasuredRepairError::{Conflict, Corrupt};
    use MeasuredTransactionBodyError::{Domain, Driver};

    let inventory = io.collection(INVENTORY);
    let row = inventory
        .find_one(doc! {"_id": keys::id(key)})
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .ok_or(Domain(Corrupt))?;
    let complete = row.get_bool("complete").ok();
    match measured_repair_attempt(complete, None) {
        MeasuredRepairAttempt::Complete => return Ok(true),
        MeasuredRepairAttempt::ReadHold => {}
        _ => return Err(Domain(Corrupt)),
    }
    measured_publication::fence_measured_in(io, session, lease)
        .await
        .map_err(publication_body_error)?;
    // A retained recompute cannot replace current evidence while an authoritative refresh hold exists.
    let minute = publication.manifest.input.minute;
    let held = inventory
        .find_one(doc! {"_id": keys::id(&keys::hold(&lease.stream.id, minute))})
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .is_some();
    if measured_repair_attempt(complete, Some(held)) != MeasuredRepairAttempt::Publish {
        return Ok(false);
    }
    measured_publication::publish_fenced(
        io,
        session,
        lease,
        publication,
        "algorithm_correction",
        false,
        MeasuredPublicationContext {
            namespace: context.namespace,
            completeness_enabled: context.completeness_enabled,
            corrupt: context.corrupt,
        },
    )
    .await
    .map_err(publication_body_error)?;
    let matched = inventory
        .update_one(
            doc! {"_id": keys::id(key), "complete": false},
            doc! {"$set": {"complete": true, "result_manifest": &publication.digest}},
        )
        .session(session)
        .await
        .map_err(Driver)?
        .matched_count;
    if !projection_matched(matched) {
        return Err(Domain(Conflict));
    }
    Ok(true)
}

// formal: core — Verify actual retained source coordinates before rebuilding frozen measurements, then fence the current head. | measured_repair_rules::measured_repair_scope
async fn repair_publication<T: ProjectionTransaction>(
    io: &T,
    stream: &MeasuredStream,
    request: &MeasuredRepair,
) -> Result<Publication, MeasuredRepairError<T::FenceError>> {
    use MeasuredRepairError::{AllocatedRecord, Conflict, Corrupt, Unavailable};

    let row = io
        .collection(EVIDENCE)
        .find_one(doc! {"_id": format!("measured:{}:{}", stream.id, request.evidence_digest)})
        .await
        .map_err(|_| Unavailable)?
        .ok_or(Corrupt)?;
    let bytes = row
        .get_binary_generic("manifest")
        .map_err(|_| Unavailable)?;
    if !completeness_retained_digest(Some(&request.evidence_digest), &hash(bytes)) {
        return Err(Corrupt);
    }
    let mut manifest: MeasuredManifest<MeasuredInput> =
        serde_json::from_slice(bytes).map_err(|_| Corrupt)?;
    let original = &manifest.input;
    if !measured_repair_scope(
        &MeasuredRepairManifest {
            version: manifest.version,
            hold: manifest.hold.as_deref(),
            minute: original.minute,
            source: &original.stream.source_stream,
            scope: source_fields(&original.stream),
        },
        &source_fields(stream),
        &request.source_stream,
        request.minute,
    ) {
        return Err(Corrupt);
    }
    let frozen = manifest.frozen.as_ref().ok_or(Corrupt)?;
    let recomputed = frozen.recompute_retained().map_err(|_| Corrupt)?;
    let head: crate::measured_export_records::FactHead<
        crate::allocated_stream_records::ResourceSnapshot,
    > = decode(
        &io.collection(INVENTORY)
            .find_one(doc! {"_id": keys::id(&keys::head(&stream.id, request.minute))})
            .await
            .map_err(|_| Unavailable)?
            .ok_or(Corrupt)?,
    )
    .map_err(|_| AllocatedRecord)?;
    if !measured_repair_predecessor(
        &head.event_id,
        &request.predecessor_event,
        resource_fields(&head.resource),
        resource_fields(&original.resource),
    ) {
        return Err(Conflict);
    }
    let result_digest = hash(
        &serde_json::to_vec(&(recomputed.fact(), &manifest.input.resource)).map_err(|_| Corrupt)?,
    );
    manifest.frozen = Some(recomputed);
    manifest.retained_from = Some(request.evidence_digest.clone());
    manifest.input.stream = stream.clone();
    manifest.input.predecessor = Some(head.clone());
    let bytes = serde_json::to_vec(&manifest).map_err(|_| Corrupt)?;
    let identity =
        DeterministicKeyTree::new(&stream.id, request.key(&stream.namespace)?, head.revision);
    Ok(MeasuredPublication {
        manifest,
        digest: hash(&bytes),
        bytes,
        result_digest: Some(result_digest),
        fact_id: head.fact_id,
        event_id: billing_id(&identity, "repair-event", ""),
        opening_id: billing_id(&identity, "repair-opening", ""),
    })
}

// formal: no decision — Borrow the measured stream fields retained by the request.
fn source_fields(stream: &MeasuredStream) -> MeasuredRepairSource<'_> {
    MeasuredRepairSource {
        stream: &stream.id,
        epoch: &stream.source_epoch,
        owner: &stream.owner,
        issuer: &stream.owner_issuer,
        namespace: &stream.namespace,
        sandbox: &stream.sandbox_id,
    }
}

// formal: no decision — Borrow the exact resource identities and generations from the actual record.
fn resource_fields(
    resource: &crate::allocated_stream_records::ResourceSnapshot,
) -> MeasuredPrepareResource<'_> {
    MeasuredPrepareResource {
        runtime_id: resource.runtime_id.as_deref(),
        runtime_generation: resource.runtime_generation,
        home_id: resource.home_id.as_deref(),
        home_generation: resource.home_generation.as_deref(),
    }
}

// formal: no decision — Expose original MongoDB driver errors to the transaction runner and retain the domain variants.
fn publication_body_error<E>(
    error: MeasuredPublicationError<E>,
) -> MeasuredTransactionBodyError<MeasuredRepairError<E>> {
    match error {
        MeasuredPublicationError::Driver(error)
        | MeasuredPublicationError::Completeness(ProjectError::Driver(error)) => {
            MeasuredTransactionBodyError::Driver(error)
        }
        error => MeasuredTransactionBodyError::Domain(MeasuredRepairError::Publication(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_repair_preserves_the_legacy_request_key() {
        let request = MeasuredRepair {
            source_stream: "00000000-0000-4000-e000-000000000002".into(),
            minute: 120,
            evidence_digest: "a".repeat(64),
            predecessor_event: "00000000-0000-4000-e000-000000000003".into(),
        };
        let literal = concat!(
            r#"{"source_stream":"00000000-0000-4000-e000-000000000002","minute":120,"evidence_digest":""#,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            r#"","predecessor_event":"00000000-0000-4000-e000-000000000003"}"#,
        );
        assert_eq!(serde_json::to_vec(&request).unwrap(), literal.as_bytes());
        assert_eq!(
            request.key::<()>("ns").ok(),
            Some(format!("repair/6e73/{}", hash(literal.as_bytes())))
        );
    }

    #[test]
    fn repair_passes_only_original_driver_errors_to_the_retry_policy() {
        let direct = MongoError::custom("fixture driver error");
        let nested = MongoError::custom("fixture completeness driver error");
        assert!(matches!(
            publication_body_error::<()>(MeasuredPublicationError::Driver(direct)),
            MeasuredTransactionBodyError::Driver(_)
        ));
        assert!(matches!(
            publication_body_error::<()>(MeasuredPublicationError::Completeness(
                ProjectError::Driver(nested)
            )),
            MeasuredTransactionBodyError::Driver(_)
        ));
        assert!(matches!(
            publication_body_error::<()>(MeasuredPublicationError::Conflict),
            MeasuredTransactionBodyError::Domain(MeasuredRepairError::Publication(
                MeasuredPublicationError::Conflict
            ))
        ));
        assert!(matches!(
            publication_body_error::<()>(MeasuredPublicationError::Completeness(
                ProjectError::Corrupt
            )),
            MeasuredTransactionBodyError::Domain(MeasuredRepairError::Publication(
                MeasuredPublicationError::Completeness(ProjectError::Corrupt)
            ))
        ));
    }
}
