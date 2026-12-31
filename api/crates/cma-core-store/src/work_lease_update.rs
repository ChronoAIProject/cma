//! Preserve revision-stable renewal when an older content snapshot is saved.

use mongodb::bson::{doc, Bson, Document};

use crate::work_schema::envelope;
use crate::worktrees::rules::cas_matched_one;

pub mod rules;
use rules::{acquisition_is_short, retain_work_step, WorkFormatFields};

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
    ) -> Result<Document, layer2_core::sandbox::store::SandboxStoreError>,
) -> Result<mongodb::results::UpdateResult, mongodb::error::Error> {
    let filter = constrain_filter(rows, filter).map_err(mongodb::error::Error::custom)?;
    let result = rows
        .update_one(filter.clone(), doc! {"$inc":{counter:1_i64}})
        .session(&mut *session)
        .await?;
    match fields {
        Some(fields) if cas_matched_one(result.matched_count) => {
            rows.update_one(filter, replacement(fields, versions))
                .session(session)
                .await
        }
        _ => Ok(result),
    }
}

/// Evaluate preservation at the write, including for nontransactional callers.
/// A different holder/fence or a cleared lease still uses the submitted value;
/// the caller's acquisition/publication filter remains responsible for authority.
// formal: core — Render the existing literal replacement and compatibility clauses. | BSON expression builder | Preserve a prior lease only for matching holder/fence and retain historical work until promotion. | work_lease_update::rules::retain_work_step
pub fn replacement(fields: Document, versions: OwnRuntimeVersions) -> Vec<Document> {
    let mut update = fields
        .iter()
        .map(|(key, value)| (key.clone(), Bson::Document(doc! {"$literal":value.clone()})))
        .collect::<Document>();
    if let Some(lease) = fields
        .get_document("record")
        .ok()
        .and_then(|record| record.get_document("work").ok())
        .and_then(|work| work.get_document("lease").ok())
    {
        let same = doc! {"$and":[
            {"$eq":["$record.work.lease.holder",{"$literal":lease.get("holder").cloned().unwrap_or(Bson::Null)}]},
            {"$eq":["$record.work.lease.fence",{"$literal":lease.get("fence").cloned().unwrap_or(Bson::Null)}]},
        ]};
        let record = fields.get_document("record").expect("lease has a record");
        let preserved = doc! {"$mergeObjects":["$$nextRecord",{"work":{
            "$mergeObjects":["$$nextRecord.work",{"lease":{
                "$mergeObjects":["$$nextRecord.work.lease",
                    {"expires_at":"$record.work.lease.expires_at"}]
            }}]
        }}]};
        // Bind the payload once so the update does not double the BSON record
        // size merely to select between retaining and completing a claim.
        update.insert(
            "record",
            doc! {"$let":{"vars":{"nextRecord":{"$literal":record.clone()}},
            "in":{"$cond":[same.clone(),preserved,"$$nextRecord"]}}},
        );
        update.insert("work_lease_expires_at",doc! {"$cond":[same,
            "$work_lease_expires_at",{"$literal":fields.get("work_lease_expires_at").cloned().unwrap_or(Bson::Null)}]});
    }
    if fields
        .get_document("record")
        .ok()
        .is_some_and(|record| record.contains_key("work"))
    {
        let record = update
            .remove("record")
            .expect("work aggregate has a record update");
        update.insert("record", doc! {"$let":{"vars":{"next":record},"in":{
            "$cond":[{"$eq":["$document_schema_version",3_i64]},
                {"$mergeObjects":["$$next",{"work":{"$mergeObjects":["$$next.work",{"authority_protocol":"renewed_v1"}]}}]},
                "$$next"]
        }}});
        update.insert(
            "document_schema_version",
            doc! {"$cond":[
            {"$and":[{"$eq":["$document_schema_version",3_i64]},
                {"$not":[{"$in":[{"$literal":fields.get("document_schema_version").cloned().unwrap_or(Bson::Null)},[
                    versions.migration,
                    versions.image_origin,
                    versions.managed_machine,
                ]]}]}]},3_i64,
            {"$literal":fields.get("document_schema_version").cloned().unwrap_or(Bson::Null)}]},
        );
    }
    preserve_historical_sandbox_work_step(&fields, &mut update);
    vec![doc! {"$set":update}]
}

/// Unpromoted legacy Sandbox writes cannot represent the retired `work.step`
/// discriminator in the typed aggregate; retain it server-side until promotion
/// moves legacy mint evidence into durable issuance custody.
// formal: core — Preserve a historical Sandbox work step on an unpromoted replacement. | BSON Document | Project lifecycle and work-field presence before emitting the original step expression. | work_lease_update::rules::retain_work_step
fn preserve_historical_sandbox_work_step(fields: &Document, update: &mut Document) {
    let record = fields.get_document("record").ok();
    let work = record.and_then(|record| record.get_document("work").ok());
    if !retain_work_step(
        record.is_some_and(|record| record.contains_key("lifecycle")),
        work.map(|work| WorkFormatFields {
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
// formal: core — Add the server-clock cap only for the submitted renewed lease protocol. | BSON expression builder | Read the exact string and preserve the original timestamp expression. | work_lease_update::rules::acquisition_is_short
pub fn acquisition(fields: Document, versions: OwnRuntimeVersions) -> Vec<Document> {
    let protocol = fields
        .get_document("record")
        .ok()
        .and_then(|record| record.get_document("work").ok())
        .and_then(|work| work.get_str("authority_protocol").ok());
    let short = acquisition_is_short(protocol);
    let mut update = replacement(fields, versions);
    if short {
        let deadline = doc! {"$dateToString":{"format":"%Y-%m-%dT%H:%M:%SZ",
        "date":{"$min":[{"$toDate":"$work_lease_expires_at"},
            {"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":15_i64}}]},"timezone":"UTC"}};
        update.push(doc! {"$set":{"work_lease_expires_at":deadline.clone(),"record.work.lease.expires_at":deadline}});
    }
    update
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
