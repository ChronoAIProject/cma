use cma_core_store::retained_provider_readback::permit_readback_rules::{
    decoded_retained_target, require_forward_controller, workspace_stop_commit_terms,
    WorkspaceStopCommitFilter,
};
use mongodb::bson::{self, doc, Bson};

#[test]
fn forward_controller_requires_the_original_authority() {
    let original = String::from("controller-a");
    let selected = require_forward_controller(Some(original.as_str()), "conflict").unwrap();
    assert!(std::ptr::eq(selected, original.as_str()));
    assert_eq!(
        require_forward_controller(None, "conflict"),
        Err("conflict")
    );
}

#[test]
fn workspace_stop_commit_preserves_the_held_filter_and_both_values() {
    let held = doc! { "_id": "sandbox-a", "op_fence": 3_i64 };
    let permit = Bson::Document(doc! { "generation": 7_i64 });
    let stop = Bson::Document(doc! { "generation": 7.0, "pod_uid": "pod-a" });
    let field = "op_runtime_transition_permit";
    let WorkspaceStopCommitFilter::PermitField {
        held: selected,
        field: selected_field,
        permit: selected_permit,
    } = workspace_stop_commit_terms(held.clone(), field, &permit, None)
    else {
        panic!("the permit-only filter must insert a field");
    };
    assert_eq!(selected, held);
    assert_eq!(selected_field, field);
    assert!(std::ptr::eq(selected_permit, &permit));

    let WorkspaceStopCommitFilter::LiteralPair {
        held: selected,
        permit: original_permit,
        stop: original_stop,
    } = workspace_stop_commit_terms(held.clone(), field, &permit, Some(&stop))
    else {
        panic!("the staged stop requires both literal equalities");
    };
    assert_eq!(selected, held);
    assert_eq!(original_permit.0, field);
    assert_eq!(original_stop.0, "op_workspace_runtime_stop_v1");
    assert!(std::ptr::eq(original_permit.1, &permit));
    assert!(std::ptr::eq(original_stop.1, &stop));
}

#[test]
fn retained_target_uses_only_a_successful_decode() {
    let original = Bson::from("target-a");
    let malformed = Bson::Document(doc! { "target": "target-b" });
    let decode = |value: Option<Bson>| value.map(bson::deserialize_from_bson::<String>);
    assert_eq!(
        decoded_retained_target(decode(Some(original))),
        Some(String::from("target-a"))
    );
    assert_eq!(decoded_retained_target(decode(Some(malformed))), None);
    assert_eq!(decoded_retained_target(decode(None)), None);
}
