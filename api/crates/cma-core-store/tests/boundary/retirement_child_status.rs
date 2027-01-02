use cma_core_store::retirement_child_rules::{
    child_known_fence, retirement_child_status_fields, ChildStatusFields, ChildStatusObservation,
    ChildStatusRefusal,
};

#[test]
fn unleased_and_zero_are_known_but_malformed_is_unknown() {
    assert_eq!(child_known_fence(None), None);
    assert_eq!(child_known_fence(Some(None)), Some(None));
    assert_eq!(child_known_fence(Some(Some(-1))), None);
    assert_eq!(child_known_fence(Some(Some(0))), Some(Some(0)));
    assert_eq!(
        child_known_fence(Some(Some(i64::MAX))),
        Some(Some(i64::MAX as u64))
    );
}

#[test]
fn retirement_keeps_lineage_refusal_and_mirrors_the_next_revision() {
    let row = || ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        same_id: true,
        same_status: true,
        same_revision: true,
        revision: Ok::<_, u8>(7),
    };
    let fields =
        |observation| retirement_child_status_fields(observation, "owner", "sandbox", "removed");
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
            same_revision: false,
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
