use cma_core_store::command_reservation_fence::{
    parent_read,
    rules::{
        parent_fence, write_matched, AdmissionCaller, ParentFencePlan, ParentReader, ParentState,
        StoredOwner,
    },
};
use mongodb::bson::doc;

#[test]
fn fenced_parent_distinguishes_absence_zero_and_corruption() {
    use ParentReader::{AccessGrant, Corrupt, Ordinary, StaleClaim};
    assert_eq!(parent_read(&doc! {}, Some(0)), AccessGrant);
    assert_eq!(parent_read(&doc! {"op_lease":null}, Some(0)), AccessGrant);
    assert_eq!(parent_read(&doc! {}, Some(1)), StaleClaim);
    assert_eq!(
        parent_read(&doc! {"op_lease":{"op_fence":1_i32}}, Some(1)),
        AccessGrant
    );
    assert_eq!(
        parent_read(&doc! {"op_lease":{"op_fence":1_i64}}, Some(1)),
        AccessGrant
    );
    assert_eq!(
        parent_read(&doc! {"op_lease":{"op_fence":1_i64}}, Some(2)),
        StaleClaim
    );
    for row in [
        doc! {"op_lease":"invalid"},
        doc! {"op_lease":{}},
        doc! {"op_lease":{"op_fence":0_i64}},
        doc! {"op_lease":{"op_fence":-1_i32}},
        doc! {"op_lease":{"op_fence":1.0}},
    ] {
        assert_eq!(parent_read(&row, None), Ordinary);
        assert_eq!(parent_read(&row, Some(0)), Corrupt);
    }
}

#[test]
fn only_owner_messages_on_stable_supported_state_can_read_fence() {
    use ParentFencePlan::{Read, RefuseRead, RefuseWrite, Write};
    let state = ParentState {
        startup_pending: false,
        is_message: true,
        has_lease_fence: false,
        sandbox_active: true,
        operation_in_flight: false,
        followup_pending: false,
        agent_available: true,
        has_policy: false,
        schema_supported: true,
        maintenance: false,
    };
    let owner = StoredOwner("owner");
    let personal = Some(AdmissionCaller("owner"));
    assert_eq!(parent_fence(state, personal, owner), Read);
    assert_eq!(
        parent_fence(state, Some(AdmissionCaller("visitor")), owner),
        Write
    );
    assert_eq!(parent_fence(state, None, owner), Write);
    for requires_write in [
        ParentState {
            startup_pending: true,
            ..state
        },
        ParentState {
            is_message: false,
            ..state
        },
        ParentState {
            has_lease_fence: true,
            ..state
        },
        ParentState {
            sandbox_active: false,
            ..state
        },
        ParentState {
            operation_in_flight: true,
            ..state
        },
        ParentState {
            followup_pending: true,
            ..state
        },
        ParentState {
            agent_available: false,
            ..state
        },
        ParentState {
            has_policy: true,
            ..state
        },
    ] {
        assert_eq!(parent_fence(requires_write, personal, owner), Write);
        assert_eq!(
            parent_fence(
                ParentState {
                    maintenance: true,
                    ..requires_write
                },
                personal,
                owner
            ),
            RefuseWrite
        );
    }
    assert_eq!(
        parent_fence(
            ParentState {
                maintenance: true,
                ..state
            },
            personal,
            owner
        ),
        RefuseRead
    );
    assert_eq!(
        parent_fence(
            ParentState {
                schema_supported: false,
                ..state
            },
            personal,
            owner
        ),
        RefuseRead
    );
}

#[test]
fn fence_write_requires_exactly_one_match() {
    assert!(write_matched(1));
    for rows in [0, 2, u64::MAX] {
        assert!(!write_matched(rows));
    }
}
