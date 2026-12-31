use cma_service_migrations::{
    capture_counter_default, capture_fence_fields, capture_field_present, capture_operation_identity,
    capture_operation_lease_fields, capture_operation_present, capture_optional_int, capture_outcome,
    capture_parent_fields, capture_release_candidate, capture_runtime_inventory,
    capture_runtime_matches, capture_scalar_equal, capture_token_seed, capture_work_lease_field,
    CaptureFenceFields, CaptureIntField, CaptureParentFields, CaptureReleaseCandidate,
    CaptureRuntime, CaptureScalar, CaptureTokenSeed, CaptureWrite, FenceField,
};
use vstd::prelude::*;

verus! {

pub fn abandoned_capture_uses_the_exact_runtime_and_typed_fields() {
    let matches = capture_scalar_equal(CaptureScalar::Int64(7), CaptureScalar::Int64(7));
    let width_differs = capture_scalar_equal(CaptureScalar::Int32(7), CaptureScalar::Int64(7));
    let null_differs = capture_scalar_equal(CaptureScalar::Missing, CaptureScalar::Null);
    assert(matches && !width_differs && !null_differs); // checks capture_scalar_equal_rule as capture-custody-scalar with custody::abandoned_capture_uses_the_exact_runtime_and_typed_fields in atomic_lifecycle::capture_hold_release::tests::runtime_custody
    let absent = capture_field_present(CaptureScalar::Missing);
    let observed = capture_field_present(CaptureScalar::Null);
    assert(absent == 0 && observed == 1); // checks capture_field_presence_rule as capture-custody-field-presence with custody::abandoned_capture_uses_the_exact_runtime_and_typed_fields in atomic_lifecycle::capture_hold_release::tests::runtime_custody
    let current = CaptureRuntime {
        total_fields: 4, id: CaptureScalar::Text("runtime"), version: CaptureScalar::Text("1"),
        bound_at: CaptureScalar::Text("1970-01-01T00:00:00Z"), generation: CaptureScalar::Int32(7),
        boot: CaptureScalar::Missing,
    };
    let foreign = CaptureRuntime {
        total_fields: 5, id: CaptureScalar::Text("runtime"), version: CaptureScalar::Text("1"),
        bound_at: CaptureScalar::Text("1970-01-01T00:00:00Z"), generation: CaptureScalar::Int64(7),
        boot: CaptureScalar::Missing,
    };
    let known = capture_runtime_inventory(&current);
    let unknown = capture_runtime_inventory(&foreign);
    assert(known && !unknown); // checks capture_runtime_inventory_rule as capture-custody-runtime-inventory with custody::abandoned_capture_uses_the_exact_runtime_and_typed_fields in atomic_lifecycle::capture_hold_release::tests::runtime_custody
    let exact = capture_runtime_matches(Some(&current), CaptureRuntime {
        total_fields: 4, id: CaptureScalar::Text("runtime"), version: CaptureScalar::Text("1"),
        bound_at: CaptureScalar::Text("1970-01-01T00:00:00Z"), generation: CaptureScalar::Int32(7),
        boot: CaptureScalar::Missing,
    });
    let changed = capture_runtime_matches(Some(&current), CaptureRuntime {
        total_fields: 4, id: CaptureScalar::Text("runtime"), version: CaptureScalar::Text("1"),
        bound_at: CaptureScalar::Text("1970-01-01T00:00:00Z"), generation: CaptureScalar::Int64(7),
        boot: CaptureScalar::Missing,
    });
    assert(exact && !changed); // checks capture_runtime_matches_rule as capture-custody-runtime-matches with custody::abandoned_capture_uses_the_exact_runtime_and_typed_fields in atomic_lifecycle::capture_hold_release::tests::runtime_custody
}

pub fn null_counters_and_lifecycle_operations_keep_the_existing_distinction() {
    let absent = capture_optional_int(CaptureScalar::Null);
    let present = capture_optional_int(CaptureScalar::Int32(7));
    let wrong_type = capture_optional_int(CaptureScalar::Text("7"));
    assert(absent is Missing && present == CaptureIntField::Value(7) && wrong_type is Invalid); // checks capture_optional_int_rule as capture-custody-optional-int with custody::null_counters_and_lifecycle_operations_keep_the_existing_distinction in atomic_lifecycle::capture_hold_release::tests::authority_custody
    let missing = capture_counter_default(CaptureScalar::Missing);
    let null = capture_counter_default(CaptureScalar::Null);
    let high = capture_counter_default(CaptureScalar::Int64(17));
    assert(missing == Some(0i64) && null.is_none() && high == Some(17i64)); // checks capture_counter_default_rule as capture-custody-counter with custody::null_counters_and_lifecycle_operations_keep_the_existing_distinction in atomic_lifecycle::capture_hold_release::tests::authority_custody
    let known = capture_operation_identity("sandbox-lifecycle-v1:own:7", "sandbox-lifecycle-v1:own:7");
    let foreign = capture_operation_identity("sandbox-lifecycle-v1:own:7", "sandbox-lifecycle-v1:other:7");
    assert(known && !foreign); // checks capture_operation_identity_rule as capture-custody-operation-identity with custody::null_counters_and_lifecycle_operations_keep_the_existing_distinction in atomic_lifecycle::capture_hold_release::tests::authority_custody
    let raw = capture_token_seed("operation", 0);
    let continuing = capture_token_seed("operation", 7);
    let refused = capture_token_seed("operation", -1);
    assert((raw matches CaptureTokenSeed::Raw(seed) && seed@ == "operation"@)
        && (continuing matches CaptureTokenSeed::Continuation { operation, qualifier, generation }
            && operation@ == "operation"@ && qualifier@ == "writer-hold"@ && generation == 7)
        && refused is Invalid); // checks capture_token_seed_rule as capture-custody-token-seed with custody::null_counters_and_lifecycle_operations_keep_the_existing_distinction in atomic_lifecycle::capture_hold_release::tests::authority_custody
    let null_operation = capture_operation_present(CaptureScalar::Null);
    let held_operation = capture_operation_present(CaptureScalar::Other);
    assert(!null_operation && held_operation); // checks capture_operation_present_rule as capture-custody-operation-presence with custody::null_counters_and_lifecycle_operations_keep_the_existing_distinction in atomic_lifecycle::capture_hold_release::tests::authority_custody
}

pub fn capture_write_preserves_parent_and_fence_binding() {
    let fields = capture_fence_fields(CaptureFenceFields {
        revision: Some(4u8), record_revision: Some(5u8), operation_fence: None,
        operation_lease: Some(7u8), next_work_fence: Some(8u8), work_lease: Some(9u8),
    });
    assert(fields@[0] == FenceField::Equal { path: "$revision", value: 4u8 } && fields@[1] == FenceField::Equal { path: "$record.revision", value: 5u8 } && fields@[2] == FenceField::Missing { path: "$op_fence" }); // checks capture_fence_fields_rule as capture-custody-fence-fields with custody::capture_write_preserves_parent_and_fence_binding in atomic_lifecycle::capture_hold_release::tests::fence_custody
    let outer = capture_operation_lease_fields(Some((Some(6u8), None)));
    let no_outer = capture_operation_lease_fields::<u8>(None);
    assert((outer matches Some(fields) && fields@[0] == FenceField::Equal { path: "$op_lease.op_fence", value: 6u8 } && fields@[1] == FenceField::Missing { path: "$op_lease.admitted_fence" }) && no_outer.is_none()); // checks capture_operation_lease_rules as capture-custody-operation-lease with custody::capture_write_preserves_parent_and_fence_binding in atomic_lifecycle::capture_hold_release::tests::fence_custody
    let work = capture_work_lease_field(Some(Some(8u8)));
    let no_work = capture_work_lease_field::<u8>(None);
    assert(work == Some(FenceField::Equal { path: "$record.lifecycle.checkpoint_capture.work.lease.fence", value: 8u8 }) && no_work.is_none()); // checks capture_work_lease_fields_rule as capture-custody-work-lease with custody::capture_write_preserves_parent_and_fence_binding in atomic_lifecycle::capture_hold_release::tests::fence_custody
    let parent = capture_parent_fields(CaptureParentFields {
        identity: Some(3u8), status: Some(5u8), embedded_status: Some(6u8), runtime: Some(7u8),
        lifecycle_operation: None, next_authority: Some(9u8), epoch_high_water: None, hold: Some(11u8),
    });
    assert(parent@[0] == FenceField::Equal { path: "$record.id", value: 3u8 } && parent@[1] == FenceField::Equal { path: "$status", value: 5u8 } && parent@[2] == FenceField::Equal { path: "$record.status", value: 6u8 } && parent@[7] == FenceField::Equal { path: "$record.lifecycle.checkpoint_capture", value: 11u8 }); // checks capture_parent_fields_rule as capture-custody-parent-fields with custody::capture_write_preserves_parent_and_fence_binding in atomic_lifecycle::capture_hold_release::tests::fence_custody
    let outcome = capture_outcome(CaptureWrite { revision: 9, epoch: 11 }, "capture", 3u8, 8u8);
    assert(outcome.category@ == "abandoned"@ && outcome.revision == 9 && outcome.epoch == 11 && outcome.capture_id == "capture" && outcome.abandoned_at == 3u8 && outcome.predecessor == 8u8); // checks capture_outcome_rule as capture-custody-outcome with custody::capture_write_preserves_parent_and_fence_binding in atomic_lifecycle::capture_hold_release::tests::fence_custody
    let held = capture_release_candidate(Some(42u8));
    let already_absent = capture_release_candidate::<u8>(None);
    assert(held == CaptureReleaseCandidate::StillHeld(42u8) && already_absent is AlreadyAbsent); // checks capture_release_candidate_rule as capture-custody-release-candidate with custody::capture_write_preserves_parent_and_fence_binding in atomic_lifecycle::capture_hold_release::tests::fence_custody
}

}
