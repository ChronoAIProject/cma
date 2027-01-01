use cma_kit_mongo::{read_record, record_bson};

use crate::DOCUMENT_SCHEMA_VERSION;
use layer2_core::sandbox::control::{SandboxControlError, SandboxControlRecord};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::IndexOptions;
use mongodb::IndexModel;

pub mod rules;
use rules::{
    control_ledger_index_plan, control_record_index_plan, every_control_index_agrees,
    indexed_control_read, validated_control_write, ControlIndexKeys, IndexValue, IndexedField,
};

// formal: core — Validate the record, then encode it with its exact indexed projections. | sandbox_control_storage::records::rules::validated_control_write
pub fn document(record: &SandboxControlRecord) -> Result<Document, SandboxControlError> {
    validated_control_write(record, SandboxControlRecord::validate, |record| {
        let scope = record.envelope.scope();
        let plan = control_record_index_plan(
            record.envelope.command_id.as_str(),
            DOCUMENT_SCHEMA_VERSION,
            record.envelope.sandbox_id.as_str(),
            &scope,
            &record.key_sha256,
            record.queued(),
            record.revision as i64,
            &record.queue_deadline,
        );
        let (id, command) = plan.id;
        let (schema, version) = plan.schema;
        let (sandbox, sandbox_id) = plan.sandbox;
        let (scope, value) = plan.scope;
        let (key, digest) = plan.key;
        let (queued, is_queued) = plan.queued;
        let (revision, number) = plan.revision;
        let (deadline, expires_at) = plan.deadline;
        Ok(doc! {
            id: command,
            schema: version,
            sandbox: sandbox_id,
            scope: value,
            key: digest,
            queued: is_queued,
            revision: number,
            deadline: expires_at,
            (plan.record): record_bson(record).map_err(|_| SandboxControlError::Corrupt)?,
        })
    })
}

// formal: core — Reject any disagreement between the decoded record and its indexed fields. | BSON Document and retained record codec | Compare the original typed index projections after record validation. | sandbox_control_storage::records::rules::indexed_control_read
pub fn read(value: &Document) -> Result<SandboxControlRecord, SandboxControlError> {
    let decoded =
        read_record(value, DOCUMENT_SCHEMA_VERSION).map_err(|_| SandboxControlError::Corrupt);
    indexed_control_read(
        decoded,
        |record| {
            let expected = document(record)?;
            let fields: Vec<_> = (expected.iter())
                .map(|(key, field)| IndexedField {
                    key,
                    observed: index_value(value.get(key)),
                    expected: index_value(Some(field)),
                })
                .collect();
            Ok(every_control_index_agrees(&fields))
        },
        SandboxControlError::Corrupt,
    )
}

// formal: blocked — Project an indexed BSON string, signed long or boolean. | BSON value | The driver type supplies the tag. Missing and other values are unusable. | control_records::control_document_keeps_the_validated_record_and_its_indexed_copies
fn index_value(value: Option<&Bson>) -> IndexValue<'_> {
    match value {
        Some(Bson::String(text)) => IndexValue::Text(text),
        Some(Bson::Int64(number)) => IndexValue::Signed(*number),
        Some(Bson::Boolean(flag)) => IndexValue::Flag(*flag),
        _ => IndexValue::Unusable,
    }
}

// formal: core — Render the five checked ledger indexes in their original order. | MongoDB index models | Encode ascending keys and the exact queued partial predicates. | sandbox_control_storage::records::rules::control_ledger_index_plan
pub fn indexes() -> Vec<IndexModel> {
    control_ledger_index_plan()
        .into_iter()
        .map(|plan| {
            let ascending = plan.direction;
            let keys = match plan.keys {
                ControlIndexKeys::Single(first) => doc! { first: ascending },
                ControlIndexKeys::Pair(first, second) => {
                    doc! { first: ascending, second: ascending }
                }
                ControlIndexKeys::Triple(first, second, third) => {
                    doc! { first: ascending, second: ascending, third: ascending }
                }
            };
            let partial = plan.partial.map(|(field, value)| doc! { field: value });
            IndexModel::builder()
                .keys(keys)
                .options(
                    IndexOptions::builder()
                        .name(plan.name.to_owned())
                        .unique(plan.unique)
                        .partial_filter_expression(partial)
                        .build(),
                )
                .build()
        })
        .collect()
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
