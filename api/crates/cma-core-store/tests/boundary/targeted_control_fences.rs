use cma_core_store::agent_commands::targeted_control_fences::{
    advance_response_fence, revision_mode,
    rules::{
        earliest_floor, output_fence, resource_order, OutputFence, ResourceFence, RevisionMode,
    },
};
use layer2_core::sandbox::agent_io::ControlRevisionPolicy;
use mongodb::bson::doc;

#[test]
fn observed_floor_is_the_earliest_retained_evidence() {
    assert_eq!(earliest_floor(None, None), None);
    assert_eq!(earliest_floor(None, Some(9)), Some(9));
    assert_eq!(earliest_floor(Some(7), None), Some(7));
    assert_eq!(earliest_floor(Some(7), Some(9)), Some(7));
    assert_eq!(earliest_floor(Some(9), Some(7)), Some(7));
}

#[test]
fn paired_interrupt_keeps_its_presentation_floor_and_current_is_excluded() {
    use RevisionMode::{Exact, PairedInterrupt, PublicCancel};
    assert_eq!(
        output_fence(PairedInterrupt, Some(7), Some(9), 7, 11),
        OutputFence {
            observed_advance: true,
            fresh_floor: Some(9),
            has_presentation: true
        },
    );
    assert_eq!(
        output_fence(PublicCancel, Some(7), Some(9), 10, 11).fresh_floor,
        Some(7)
    );
    assert_eq!(
        output_fence(Exact, Some(7), Some(9), 10, 11).fresh_floor,
        None
    );
    assert!(!output_fence(PublicCancel, Some(7), Some(9), 6, 11).observed_advance);
    assert!(!output_fence(PublicCancel, Some(7), Some(9), 11, 11).observed_advance);
    assert!(!output_fence(PairedInterrupt, Some(7), None, 7, 11).has_presentation);
}

#[test]
fn each_original_policy_keeps_its_own_fresh_floor() {
    for (policy, floor) in [
        (ControlRevisionPolicy::PublicCancel, Some(7)),
        (ControlRevisionPolicy::PairedInterrupt, Some(9)),
        (ControlRevisionPolicy::Exact, None),
    ] {
        let fence = output_fence(revision_mode(policy), Some(7), Some(9), 10, 11);
        assert_eq!(fence.fresh_floor, floor, "{policy:?}");
    }
}

#[test]
fn response_fence_requires_positive_int64_and_refuses_overflow() {
    assert_eq!(advance_response_fence(&doc! {}), Some(1));
    assert_eq!(
        advance_response_fence(&doc! {"explicit_control_admission_fence": 7_i64}),
        Some(8)
    );
    assert_eq!(
        advance_response_fence(&doc! {"explicit_control_admission_fence": i64::MAX - 1}),
        Some(i64::MAX as u64)
    );
    for row in [
        doc! {"explicit_control_admission_fence": 0_i64},
        doc! {"explicit_control_admission_fence": -1_i64},
        doc! {"explicit_control_admission_fence": 1_i32},
        doc! {"explicit_control_admission_fence": i64::MAX},
        doc! {"explicit_control_admission_fence": null},
    ] {
        assert_eq!(advance_response_fence(&row), None);
    }
}

#[test]
fn resource_plan_keeps_exact_agent_before_exact_parent() {
    let [first, second] = resource_order("agent-one", ("sandbox-one", 42_u64));
    assert!(matches!(first, ResourceFence::Agent("agent-one")));
    assert!(matches!(
        second,
        ResourceFence::Sandbox(("sandbox-one", 42))
    ));
}
