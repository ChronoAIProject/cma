use cma_core_store::sandbox_control_storage::records::rules::{control_index_agrees, IndexValue};
use IndexValue::{Flag, Signed, Text, Unusable};

#[test]
fn record_readback_preserves_refusal_order_and_exact_row() {
    use cma_core_store::sandbox_control_storage::records::rules::indexed_control_read;

    const MISMATCH: &str = "indexes disagree";
    assert_eq!(
        indexed_control_read(
            Err::<u32, _>("decode failed"),
            |_| panic!("invalid record was compared"),
            MISMATCH
        ),
        Err("decode failed")
    );
    assert_eq!(
        indexed_control_read(
            Ok("record-a"),
            |record| {
                assert_eq!(*record, "record-a");
                Err("projection failed")
            },
            MISMATCH
        ),
        Err("projection failed")
    );
    assert_eq!(
        indexed_control_read(Ok("record-a"), |record| Ok(*record == "record-b"), MISMATCH),
        Err(MISMATCH)
    );
    assert_eq!(
        indexed_control_read(Ok("record-b"), |record| Ok(*record == "record-b"), MISMATCH),
        Ok("record-b")
    );
}

#[test]
fn control_indexes_keep_exact_identity_and_bson_types() {
    assert!(control_index_agrees(
        "sandbox_id",
        Text("sbx_a"),
        Text("sbx_a")
    ));
    assert!(!control_index_agrees(
        "sandbox_id",
        Text("sbx_b"),
        Text("sbx_a")
    ));
    assert!(!control_index_agrees("revision", Unusable, Signed(1)));
    assert!(!control_index_agrees("revision", Text("1"), Signed(1)));
    assert!(!control_index_agrees("queued", Flag(false), Flag(true)));
    assert!(control_index_agrees("record", Unusable, Unusable));
}

#[test]
fn pending_custody_uses_a_unique_sandbox_index_only_while_queued() {
    use cma_core_store::sandbox_control_storage::records::indexes;
    use mongodb::bson::doc;

    let models = indexes();
    let names: Vec<_> = models
        .iter()
        .map(|model| model.options.as_ref().unwrap().name.as_deref().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "sandbox_control_observations",
            "sandbox_control_idempotency",
            "sandbox_control_discovery",
            "sandbox_control_applied_history",
            "sandbox_control_pending",
        ]
    );
    let pending = &models[4];
    let options = pending.options.as_ref().unwrap();
    assert_eq!(pending.keys, doc! { "sandbox_id": 1 });
    assert_eq!(options.unique, Some(true));
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! { "queued": true })
    );

    let history = &models[3];
    let options = history.options.as_ref().unwrap();
    let expected = doc! { "sandbox_id": 1, "record.status.at": 1 };
    assert!(history.keys.iter().eq(expected.iter()));
    assert_eq!(options.unique, Some(false));
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! { "queued": false })
    );
}

#[test]
fn command_record_projection_keeps_exact_indexed_values() {
    use cma_core_store::sandbox_control_storage::records::rules::control_record_index_plan;
    let plan = control_record_index_plan(
        "command-a",
        1,
        "sandbox-b",
        "owner-scope",
        "digest",
        true,
        2,
        "2026-12-31T00:00:00Z",
    );
    assert_eq!(plan.id, ("_id", "command-a"));
    assert_eq!(plan.schema, ("document_schema_version", 1));
    assert_eq!(plan.sandbox, ("sandbox_id", "sandbox-b"));
    assert_eq!(plan.scope, ("scope", "owner-scope"));
    assert_eq!(plan.key, ("key_sha256", "digest"));
    assert_eq!(plan.queued, ("queued", true));
    assert_eq!(plan.revision, ("revision", 2));
    assert_eq!(plan.deadline, ("queue_deadline", "2026-12-31T00:00:00Z"));
    assert_eq!(plan.record, "record");
}
