use cma_runtime::ledger_import_json::{
    JsonAdmission, json_admission, json_node_charge, json_node_quota,
};

#[test]
fn new_document_receives_4096_nodes() {
    assert_eq!(json_node_quota(), Some(4096));
}

#[test]
fn last_node_is_charged_and_exhaustion_is_sticky() {
    assert_eq!(json_node_charge(Some(1)), Some(0));
    assert_eq!(json_node_charge(Some(0)), None);
    assert_eq!(json_node_charge(None), None);
}

#[test]
fn node_exhaustion_precedes_decoder_refusal() {
    assert_eq!(
        json_admission(None, Err("invalid")),
        JsonAdmission::Capacity(4097)
    );
    assert_eq!(
        json_admission(Some(0), Err("invalid")),
        JsonAdmission::Invalid
    );
    assert_eq!(
        json_admission(Some(0), Ok::<(), &str>(())),
        JsonAdmission::CheckEnd
    );
}
