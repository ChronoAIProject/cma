//! Preserve revision-stable renewal when an older content snapshot is saved.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};

use crate::stored_value::{document, readable, text, StoredNull, StoredValue};
use crate::work_schema::envelope;
use crate::worktrees::rules::cas_matched_one;

pub mod rules;
use rules::{
    acquisition_is_short, expiry_source, promotion_plan, retain_work_step, short_term,
    LeaseIdentity, ValueSource, WorkFormatFields,
};

pub use layer2_core::sandbox::store::{
    sandbox_content_matches as sandbox_matches, workspace_content_matches as workspace_matches,
};

/// Versions that already carry their own runtime provenance.
#[derive(Clone, Copy)]
pub struct OwnRuntimeVersions {
    pub migration: i64,
    pub image_origin: i64,
    pub managed_machine: i64,
}

/// The versions of the envelopes whose runtime fields a replacement preserves.
pub const OWN_RUNTIME_VERSIONS: OwnRuntimeVersions = OwnRuntimeVersions {
    migration: envelope::RUNTIME_MIGRATION_VERSION,
    image_origin: envelope::RUNTIME_IMAGE_ORIGIN_VERSION,
    managed_machine: envelope::MANAGED_MACHINE_ORIGIN_VERSION,
};

/// Keep the driver's existing increment validation and overflow behavior.
/// Both writes belong to the caller's transaction; no intermediate state is
/// published, and an increment does not change the content-revision filter.
// formal: core — Increment once and replace the same content only after one matched row. | MongoDB driver and caller session | Keep the existing scoped filter and use the original driver result and optional fields. Also decided by work_lease_update::rules::retain_work_step. | worktrees::rules::cas_matched_one
pub async fn with_fence(
    rows: &mongodb::Collection<Document>,
    filter: Document,
    fields: Option<Document>,
    counter: &str,
    session: &mut mongodb::ClientSession,
    versions: OwnRuntimeVersions,
    constrain_filter: fn(
        &mongodb::Collection<Document>,
        Document,
    ) -> Result<Document, SandboxStoreError>,
) -> Result<mongodb::results::UpdateResult, mongodb::error::Error> {
    let filter = constrain_filter(rows, filter).map_err(mongodb::error::Error::custom)?;
    let result = rows
        .update_one(filter.clone(), doc! {"$inc":{counter:1_i64}})
        .session(&mut *session)
        .await?;
    match fields {
        Some(fields) if cas_matched_one(result.matched_count) => {
            let replacement =
                replacement(fields, versions).map_err(mongodb::error::Error::custom)?;
            rows.update_one(filter, replacement).session(session).await
        }
        _ => Ok(result),
    }
}

/// Evaluate preservation at the write, including for nontransactional callers.
/// A different holder/fence or a cleared lease still uses the submitted value;
/// the caller's acquisition/publication filter remains responsible for authority.
// formal: core — Render the existing literal replacement and compatibility clauses. | BSON expression builder | Write the proved source of both expiries and the promotion of a version 3 row. A record that submits no work or no lease has no clause for it, one that cannot be read is refused. Also decided by stored_value::rules::readable, work_lease_update::rules::promotion_plan, work_lease_update::rules::retain_work_step. | work_lease_update::rules::expiry_source
pub fn replacement(
    fields: Document,
    versions: OwnRuntimeVersions,
) -> Result<Vec<Document>, SandboxStoreError> {
    let submitted = submitted_work(&fields)?;
    let mut update = fields
        .iter()
        .map(|(key, value)| (key.clone(), Bson::Document(doc! {"$literal":value.clone()})))
        .collect::<Document>();
    if let SubmittedWork {
        record: Some(record),
        lease: Some(lease),
        ..
    } = submitted
    {
        let source = expiry_source();
        let identity = source.same_claim.map(|field| match field {
            LeaseIdentity::Holder => doc! {"$eq":["$record.work.lease.holder",{"$literal":lease.get("holder").cloned().unwrap_or(Bson::Null)}]},
            LeaseIdentity::Fence => doc! {"$eq":["$record.work.lease.fence",{"$literal":lease.get("fence").cloned().unwrap_or(Bson::Null)}]},
        });
        let same = doc! {"$and":identity.to_vec()};
        let next_record = |source| match source {
            ValueSource::Submitted => Bson::String("$$nextRecord".into()),
            ValueSource::Stored => Bson::Document(doc! {"$mergeObjects":["$$nextRecord",{"work":{
                "$mergeObjects":["$$nextRecord.work",{"lease":{
                    "$mergeObjects":["$$nextRecord.work.lease",
                        {"expires_at":"$record.work.lease.expires_at"}]
                }}]
            }}]}),
        };
        let next_expiry = |source| match source {
            ValueSource::Stored => Bson::String("$work_lease_expires_at".into()),
            ValueSource::Submitted => Bson::Document(
                doc! {"$literal":fields.get("work_lease_expires_at").cloned().unwrap_or(Bson::Null)},
            ),
        };
        // Bind the payload once so the update does not double the BSON record
        // size merely to select between retaining and completing a claim.
        update.insert(
            "record",
            doc! {"$let":{"vars":{"nextRecord":{"$literal":record.clone()}},
            "in":{"$cond":[same.clone(),next_record(source.on_same_claim),next_record(source.otherwise)]}}},
        );
        update.insert(
            "work_lease_expires_at",
            doc! {"$cond":[same,next_expiry(source.on_same_claim),next_expiry(source.otherwise)]},
        );
    }
    if submitted.work.is_some() {
        let record = update
            .remove("record")
            .expect("work aggregate has a record update");
        let plan = promotion_plan(
            versions.migration,
            versions.image_origin,
            versions.managed_machine,
        );
        let promoted = doc! {"$eq":["$document_schema_version",plan.promoted_version]};
        update.insert("record", doc! {"$let":{"vars":{"next":record},"in":{
            "$cond":[promoted.clone(),
                {"$mergeObjects":["$$next",{"work":{"$mergeObjects":["$$next.work",{"authority_protocol":plan.protocol}]}}]},
                "$$next"]
        }}});
        update.insert(
            "document_schema_version",
            doc! {"$cond":[
            {"$and":[promoted,
                {"$not":[{"$in":[{"$literal":fields.get("document_schema_version").cloned().unwrap_or(Bson::Null)},plan.own_versions.to_vec()]}]}]},plan.promoted_version,
            {"$literal":fields.get("document_schema_version").cloned().unwrap_or(Bson::Null)}]},
        );
    }
    preserve_historical_sandbox_work_step(submitted, &mut update);
    Ok(vec![doc! {"$set":update}])
}

/// The parts of a submitted record that its clauses read.
#[derive(Clone, Copy)]
struct SubmittedWork<'a> {
    record: Option<&'a Document>,
    work: Option<&'a Document>,
    lease: Option<&'a Document>,
}

/// The typed aggregates leave an empty field out, so a Null is no missing one.
// formal: core — Read the record of a replacement with its work and its lease. | BSON Document | A missing part has no parts below it. Every part that cannot be read is refused alike. | stored_value::rules::readable
fn submitted_work(fields: &Document) -> Result<SubmittedWork<'_>, SandboxStoreError> {
    let record = submitted_part(document(fields.get("record"), StoredNull::IsMalformed))?;
    let work = submitted_part(document(
        record.and_then(|record| record.get("work")),
        StoredNull::IsMalformed,
    ))?;
    let lease = submitted_part(document(
        work.and_then(|work| work.get("lease")),
        StoredNull::IsMalformed,
    ))?;
    Ok(SubmittedWork {
        record,
        work,
        lease,
    })
}

// formal: core — Refuse a part of a submitted record that cannot be read. | stored_value::rules::readable
fn submitted_part<T>(part: StoredValue<T>) -> Result<Option<T>, SandboxStoreError> {
    let invalid = SandboxStoreError::Corrupt("invalid work record in a replacement".into());
    readable(part, invalid)
}

/// Unpromoted legacy Sandbox writes cannot represent the retired `work.step`
/// discriminator in the typed aggregate; retain it server-side until promotion
/// moves legacy mint evidence into durable issuance custody.
// formal: core — Preserve a historical Sandbox work step on an unpromoted replacement. | BSON Document | Project lifecycle and work-field presence before emitting the original step expression. | work_lease_update::rules::retain_work_step
fn preserve_historical_sandbox_work_step(submitted: SubmittedWork<'_>, update: &mut Document) {
    if !retain_work_step(
        submitted
            .record
            .is_some_and(|record| record.contains_key("lifecycle")),
        submitted.work.map(|work| WorkFormatFields {
            authority_protocol: work.contains_key("authority_protocol"),
            historical_step: work.contains_key("step"),
        }),
    ) {
        return;
    }
    let record = update
        .remove("record")
        .expect("sandbox aggregate has a record update");
    update.insert(
        "record",
        doc! {
            "$let": {
                "vars": {"candidate": record},
                "in": {
                    "$cond": [
                        {
                            "$and": [
                                {"$eq": [{"$type": "$record.work.step"}, "object"]},
                                {"$eq": [{"$type": "$$candidate.work.authority_protocol"}, "missing"]},
                                {"$eq": [{"$type": "$record.work.authority_protocol"}, "missing"]},
                            ]
                        },
                        {
                            "$mergeObjects": [
                                "$$candidate",
                                {
                                    "work": {
                                        "$mergeObjects": [
                                            "$$candidate.work",
                                            {"step": "$record.work.step"},
                                        ]
                                    }
                                },
                            ]
                        },
                        "$$candidate",
                    ]
                },
            }
        },
    );
}

/// Cap a newly acquired short claim using Mongo time, independently of caller
/// clock skew. Existing long claims keep their original OFF-mode representation.
// formal: core — Add the server-clock cap only for the submitted renewed lease protocol. | BSON expression builder | Read the exact string and write the proved term. A protocol that cannot be read is refused. Also decided by stored_value::rules::readable, work_lease_update::rules::short_term. | work_lease_update::rules::acquisition_is_short
pub fn acquisition(
    fields: Document,
    versions: OwnRuntimeVersions,
) -> Result<Vec<Document>, SandboxStoreError> {
    let work = submitted_work(&fields)?.work;
    let protocol = work.and_then(|work| work.get("authority_protocol"));
    let protocol = submitted_part(text(protocol, StoredNull::IsMalformed))?;
    let short = acquisition_is_short(protocol);
    let mut update = replacement(fields, versions)?;
    if short {
        let term = short_term();
        let deadline = doc! {"$dateToString":{"format":"%Y-%m-%dT%H:%M:%SZ",
        "date":{(term.operator):[{"$toDate":"$work_lease_expires_at"},
            {"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":term.seconds}}]},"timezone":"UTC"}};
        update.push(doc! {"$set":{"work_lease_expires_at":deadline.clone(),"record.work.lease.expires_at":deadline}});
    }
    Ok(update)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replacement(fields: Document) -> Vec<Document> {
        super::replacement(
            fields,
            OwnRuntimeVersions {
                migration: 5,
                image_origin: 6,
                managed_machine: 7,
            },
        )
        .unwrap()
    }

    #[test]
    fn preserves_historical_step_only_for_unpromoted_sandbox_writes() {
        let unpromoted = replacement(doc! {
            "document_schema_version": 1_i64,
            "record": {"lifecycle": {}, "work": {"attempts": 1_i64}},
        });
        let unpromoted_record = unpromoted[0]
            .get_document("$set")
            .unwrap()
            .get_document("record")
            .unwrap();
        assert!(unpromoted_record
            .get_document("$let")
            .unwrap()
            .get_document("vars")
            .unwrap()
            .contains_key("candidate"));

        let promoted = replacement(doc! {
            "document_schema_version": 3_i64,
            "record": {"lifecycle": {}, "work": {"authority_protocol": "renewed_v1"}},
        });
        let promoted_record = promoted[0]
            .get_document("$set")
            .unwrap()
            .get_document("record")
            .unwrap();
        assert!(!promoted_record
            .get_document("$let")
            .unwrap()
            .get_document("vars")
            .unwrap()
            .contains_key("candidate"));

        let workspace = replacement(doc! {
            "document_schema_version": 1_i64,
            "record": {"work": {"attempts": 1_i64}},
        });
        let workspace_record = workspace[0]
            .get_document("$set")
            .unwrap()
            .get_document("record")
            .unwrap();
        assert!(!workspace_record
            .get_document("$let")
            .unwrap()
            .get_document("vars")
            .unwrap()
            .contains_key("candidate"));
    }
}
