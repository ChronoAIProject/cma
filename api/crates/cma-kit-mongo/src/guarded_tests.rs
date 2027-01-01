use super::*;

const SCHEMA: LifecycleSchema = LifecycleSchema {
    generation: "generation",
    nested_generations: ["record.first.generation", "record.second.generation"],
    terminal: ["closed", "ended", "gone"],
};

#[test]
fn mutations_cannot_rewrite_protected_paths() {
    for mutation in [
        doc! { "$set": { "op_lease": {} } },
        doc! { "$unset": { "op_lease.op_fence": "" } },
        doc! { "$inc": { "op_lease.op_fence.child": 1 } },
        doc! { "$rename": { "other": "op_lease.op_fence" } },
        doc! { "op_lease": {} },
        doc! { "$set": ["op_lease.op_fence"] },
    ] {
        assert!(validate_mutation(&mutation, &[FENCE_PATH]).is_err());
    }
    assert!(validate_mutation(
        &doc! { "$set": { "op_lease.phase": "draining" } },
        &[FENCE_PATH]
    )
    .is_ok());
    let protected = rules::guarded_generation_fields(&SCHEMA);
    assert_eq!(protected, [LEASE, STATUS, "generation"]);
    for path in protected {
        assert!(validate_mutation(&doc! { "$set": { path: 4 } }, &protected).is_err());
    }
}

#[test]
fn stored_fences_use_nonnegative_bson_integers() {
    for fence in [Bson::Int32(4), Bson::Int64(4)] {
        assert_eq!(
            stored_fence(&doc! { LEASE: { FENCE: fence } }).unwrap(),
            Some(4)
        );
    }
    for invalid in [
        doc! { LEASE: { FENCE: -1 } },
        doc! { LEASE: { FENCE: 4.0 } },
        doc! { LEASE: {} },
        doc! { LEASE: false },
    ] {
        assert!(stored_fence(&invalid).is_err());
    }
    assert_eq!(stored_fence(&doc! { LEASE: Bson::Null }).unwrap(), None);
    assert_eq!(stored_fence(&doc! {}).unwrap(), None);
}
