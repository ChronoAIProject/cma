use cma_kit_mongo::{read_record, record_bson};

use crate::DOCUMENT_SCHEMA_VERSION;
use layer2_core::sandbox::control::{SandboxControlError, SandboxControlRecord};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::IndexOptions;
use mongodb::IndexModel;

pub mod rules;
use rules::{control_index_agrees, IndexValue};

// formal: blocked — Encode the command record and exact indexed projections. | BSON and Sandbox control record | sandbox_controls_index_record_disagreement_and_forged_reservation_fail_closed
pub fn document(record: &SandboxControlRecord) -> Result<Document, SandboxControlError> {
    record.validate()?;
    Ok(doc! {
        "_id": record.envelope.command_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "sandbox_id": record.envelope.sandbox_id.as_str(),
        "scope": record.envelope.scope(),
        "key_sha256": &record.key_sha256,
        "queued": record.queued(),
        "revision": record.revision as i64,
        "queue_deadline": &record.queue_deadline,
        "record": record_bson(record).map_err(|_| SandboxControlError::Corrupt)?,
    })
}

// formal: core — Reject any disagreement between the decoded record and its indexed fields. | BSON Document and retained record codec | Compare the original typed index projections after record validation. | sandbox_control_storage::records::rules::control_index_agrees
pub fn read(value: &Document) -> Result<SandboxControlRecord, SandboxControlError> {
    let record: SandboxControlRecord =
        read_record(value, DOCUMENT_SCHEMA_VERSION).map_err(|_| SandboxControlError::Corrupt)?;
    let expected = document(&record)?;
    if expected.iter().any(|(key, field)| {
        !control_index_agrees(key, index_value(value.get(key)), index_value(Some(field)))
    }) {
        return Err(SandboxControlError::Corrupt);
    }
    Ok(record)
}

// formal: no decision — Project the existing indexed BSON string, signed long or boolean tag.
fn index_value(value: Option<&Bson>) -> IndexValue<'_> {
    match value {
        Some(Bson::String(text)) => IndexValue::Text(text),
        Some(Bson::Int64(number)) => IndexValue::Signed(*number),
        Some(Bson::Boolean(flag)) => IndexValue::Flag(*flag),
        _ => IndexValue::Unusable,
    }
}

// formal: blocked — Preserve the control ledger index names, key order, uniqueness and partial filters. | MongoDB index models | sandbox_control_indexes_preserve_order_keys_and_partial_filters
pub fn indexes() -> Vec<IndexModel> {
    let mut indexes = Vec::new();
    for (name, keys, unique, partial) in [
        (
            "sandbox_control_observations",
            doc! { "queued": 1, "record.admitted_at": 1, "queue_deadline": 1 },
            false,
            None,
        ),
        (
            "sandbox_control_idempotency",
            doc! { "scope": 1, "key_sha256": 1 },
            true,
            None,
        ),
        (
            "sandbox_control_discovery",
            doc! { "queued": 1, "_id": 1 },
            false,
            None,
        ),
        (
            "sandbox_control_applied_history",
            doc! { "sandbox_id": 1, "record.status.at": 1 },
            false,
            Some(doc! { "queued": false }),
        ),
        (
            "sandbox_control_pending",
            doc! { "sandbox_id": 1 },
            true,
            Some(doc! { "queued": true }),
        ),
    ] {
        indexes.push(
            IndexModel::builder()
                .keys(keys)
                .options(
                    IndexOptions::builder()
                        .name(name.to_owned())
                        .unique(unique)
                        .partial_filter_expression(partial)
                        .build(),
                )
                .build(),
        );
    }
    indexes
}

#[cfg(test)]
#[test]
fn sandbox_control_indexes_preserve_order_keys_and_partial_filters() {
    let models = indexes();
    let expected = [
        (
            "sandbox_control_observations",
            doc! {"queued": 1, "record.admitted_at": 1, "queue_deadline": 1},
            false,
            None,
        ),
        (
            "sandbox_control_idempotency",
            doc! {"scope": 1, "key_sha256": 1},
            true,
            None,
        ),
        (
            "sandbox_control_discovery",
            doc! {"queued": 1, "_id": 1},
            false,
            None,
        ),
        (
            "sandbox_control_applied_history",
            doc! {"sandbox_id": 1, "record.status.at": 1},
            false,
            Some(doc! {"queued": false}),
        ),
        (
            "sandbox_control_pending",
            doc! {"sandbox_id": 1},
            true,
            Some(doc! {"queued": true}),
        ),
    ];
    assert_eq!(models.len(), expected.len());
    for (model, (name, keys, unique, partial)) in models.into_iter().zip(expected) {
        assert!(model.keys.iter().eq(keys.iter()));
        let options = model.options.unwrap();
        assert_eq!(options.name.as_deref(), Some(name));
        assert_eq!(options.unique, Some(unique));
        assert_eq!(options.partial_filter_expression, partial);
    }
}
