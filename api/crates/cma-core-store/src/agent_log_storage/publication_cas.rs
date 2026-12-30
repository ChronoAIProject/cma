//! Shared compare-and-swap documents for Agent log publication.

use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::{doc, Bson, Document};

use super::{INTEGRITY_FIELD, QUARANTINE_FIELD};
use crate::{
    agent_log_reader_rules::{
        publication_field_allowed, publication_sequence, PublicationSequenceField, SourceFormat,
    },
    agent_log_segments::{corrupt, Head, FORMAT},
};

pub struct AggregateUpdate {
    /// Existing validated domain/lease predicate; publication adds source guards.
    pub filter: Document,
    /// `agent_replacement_fields(next)` plus caller-owned checkpoint/domain fields.
    /// Omit segment/schema/integrity fields; publication owns those and last_seq.
    pub fields: Document,
}

/// Bind the caller's update to the captured Agent and original log format.
// formal: blocked — Compare the canonical replacement and bind the exact BSON predicates and fields. | Agent and BSON | writer_rejects_stale_domain_fence_mismatched_result_and_different_session
pub fn aggregate_update(
    current: &Agent,
    next_sequence: u64,
    source: SourceFormat,
    before: &Head,
    head: &Head,
    canonical: &Document,
    aggregate: AggregateUpdate,
) -> Result<(Document, Document), SandboxStoreError> {
    let mut fields = aggregate.fields;
    // The caller provides its full existing Agent replacement fields. Require
    // exact agreement with the planned result, including derived query fields.
    // Extra caller-owned checkpoint/domain fields remain in the same update.
    for (field, expected) in canonical {
        if fields.get(field) != Some(expected) {
            return Err(corrupt());
        }
    }
    for key in fields.keys() {
        let shadows_canonical = key
            .split_once('.')
            .is_some_and(|(base, _)| canonical.contains_key(base));
        if !publication_field_allowed(key, shadows_canonical) {
            return Err(corrupt());
        }
    }
    let supplied = match fields.get("last_seq") {
        None => PublicationSequenceField::Missing,
        Some(Bson::Int64(value)) => PublicationSequenceField::Int64(*value),
        Some(_) => PublicationSequenceField::Other,
    };
    let next_seq = publication_sequence(next_sequence, supplied).ok_or_else(corrupt)?;
    fields.insert("last_seq", next_seq);
    fields.insert("document_schema_version", 2_i64);
    fields.insert("agent_log_format", FORMAT);
    fields.insert("agent_log_incarnation", &head.incarnation);
    fields.insert("agent_log_head_revision", head.revision);
    let source_format = match source {
        SourceFormat::Legacy => doc! {
            "document_schema_version":1_i64,"agent_log_format":{"$exists":false},
            "agent_log_incarnation":{"$exists":false},"agent_log_head_revision":{"$exists":false},
        },
        SourceFormat::Segmented => doc! {
            "document_schema_version":2_i64,"agent_log_format":FORMAT,
            "agent_log_incarnation":&before.incarnation,"agent_log_head_revision":before.revision,
        },
    };
    let bound = doc! {
        "_id":current.id.as_str(),"revision":i64::try_from(current.revision).map_err(|_| corrupt())?,
        "record.revision":i64::try_from(current.revision).map_err(|_| corrupt())?,
        "last_seq":before.last_seq,"record.conversation.last_seq":before.last_seq,
        "record.conversation.runtime_generation":current.conversation.runtime_generation
            .map(i64::try_from).transpose().map_err(|_| corrupt())?,
        "record.conversation.conversation_id":&current.conversation.conversation_id,
        "status":current.status.name(),
        "creation_key":&current.creation_key,"creation_fingerprint":&current.creation_fingerprint,
        "record.created_at":&current.created_at,"owner":current.owner.as_str(),
        "sandbox_id":current.sandbox_id.as_str(),"workspace_id":current.workspace_id.as_str(),
        "channel_history_seal":{"$exists":false},"channel_reuse_cleanup_execution":{"$exists":false},
        QUARANTINE_FIELD:{"$exists":false},
    };
    Ok((
        doc! {"$and":[aggregate.filter, bound, source_format]},
        doc! {"$set":fields,"$unset":{INTEGRITY_FIELD:""}},
    ))
}

/// Match the exact stored projection acknowledged by the prepared delta.
// formal: blocked — Encode the captured projection identity and progress. | BSON | writer_rollover_commits_original_batch_head_projection_and_receipt_together
pub fn projection_filter(before: &Head, through: i64, revision: i64) -> Document {
    doc! {
        "_id": &before.agent_id,
        "format_version": before.projection_format,
        "incarnation": &before.incarnation,
        "evidence_generation": &before.evidence_generation,
        "through_seq": through,
        "head_revision": revision,
    }
}
