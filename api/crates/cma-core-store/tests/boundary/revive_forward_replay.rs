use cma_core_store::retained_provider_readback::revive_forward_replay::revive_forward_replay_row_matches;
use mongodb::bson::{doc, Bson};

#[test]
fn the_forward_replay_needs_both_scalar_digests() {
    let row = doc! {
        "op_revive_dispatch": {"payload_sha256": "dispatch"},
        "op_revive_receipt_sha256": "receipt",
    };
    assert!(revive_forward_replay_row_matches(&row, "dispatch", "receipt"));
    assert!(!revive_forward_replay_row_matches(&row, "other", "receipt"));
    assert!(!revive_forward_replay_row_matches(&row, "dispatch", "other"));
    assert!(!revive_forward_replay_row_matches(&row, "receipt", "dispatch"));

    for (field, value) in [
        ("op_revive_dispatch", Bson::Array(vec![doc! {"payload_sha256": "dispatch"}.into()])),
        ("op_revive_dispatch", doc! {"payload_sha256": ["dispatch"]}.into()),
        ("op_revive_dispatch", doc! {}.into()),
        ("op_revive_receipt_sha256", Bson::from(vec!["receipt"])),
    ] {
        let mut invalid = row.clone();
        invalid.insert(field, value);
        assert!(!revive_forward_replay_row_matches(&invalid, "dispatch", "receipt"));
    }
    let mut missing_receipt = row;
    missing_receipt.remove("op_revive_receipt_sha256");
    assert!(!revive_forward_replay_row_matches(&missing_receipt, "dispatch", "receipt"));
}
