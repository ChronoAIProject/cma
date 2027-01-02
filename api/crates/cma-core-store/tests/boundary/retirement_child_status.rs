use cma_core_store::retirement_child_rules::{
    child_known_fence, retirement_child_status_fields, ChildStatusFields, ChildStatusObservation,
    ChildStatusRefusal,
};

#[test]
fn unleased_and_zero_are_known_but_malformed_is_unknown() {
    use cma_core_store::retirement_child_rules::ChildFenceObservation::*;
    for observed in [
        LeaseWrongType,
        FenceMissing,
        FenceNull,
        FenceWrongType,
        FenceInt32(-1),
        FenceInt64(-1),
    ] {
        assert_eq!(child_known_fence(observed), None);
    }
    assert_eq!(child_known_fence(LeaseMissing), Some(None));
    assert_eq!(child_known_fence(LeaseNull), Some(None));
    assert_eq!(child_known_fence(FenceInt32(0)), Some(Some(0)));
    assert_eq!(
        child_known_fence(FenceInt64(i64::MAX)),
        Some(Some(i64::MAX as u64))
    );
}

#[test]
fn retirement_keeps_lineage_refusal_and_mirrors_the_next_revision() {
    let row = || ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        id: (Some(&1u8), Some(&1u8)),
        status: (Some(&2u8), Some(&2u8)),
        mirror_revision: (Some(&3u8), Some(&3u8)),
        revision: Ok::<_, u8>(7),
    };
    let fields = |observation| {
        retirement_child_status_fields(observation, "owner", "sandbox", "removed", |a, b| a == b)
    };
    assert_eq!(
        fields(Ok(row())),
        Ok(ChildStatusFields {
            status: ("status", "removed"),
            record_status: ("record.status", "removed"),
            revision: ("revision", 8),
            record_revision: ("record.revision", 8),
        })
    );
    assert_eq!(fields(Err(6)), Err(ChildStatusRefusal::Decode(6)));
    assert_eq!(
        fields(Ok(ChildStatusObservation {
            mirror_revision: (Some(&3u8), Some(&4u8)),
            revision: Err(5),
            ..row()
        })),
        Err(ChildStatusRefusal::Lineage)
    );
    assert_eq!(
        fields(Ok(ChildStatusObservation {
            revision: Err(5),
            ..row()
        })),
        Err(ChildStatusRefusal::Decode(5))
    );
    assert_eq!(
        fields(Ok(ChildStatusObservation {
            revision: Ok(i64::MAX),
            ..row()
        })),
        Err(ChildStatusRefusal::RevisionOverflow)
    );
}
