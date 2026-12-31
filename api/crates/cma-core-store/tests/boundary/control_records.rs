use cma_core_store::sandbox_control_storage::records::rules::{control_index_agrees, IndexValue};
use IndexValue::{Flag, Signed, Text, Unusable};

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
