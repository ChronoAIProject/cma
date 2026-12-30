use cma_core_store::targeted_control_fence::{
    advance_response_fence, fence_resources,
    rules::{earliest_floor, output_fence, OutputFence, ResourceFence, RevisionMode},
};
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

#[tokio::test]
async fn resource_writes_run_agent_before_sandbox_and_stop_on_refusal() {
    use ResourceFence::{Agent, Sandbox};
    for (refusal, expected, outcome) in [
        (None, &[Agent, Sandbox][..], Ok(())),
        (Some(Agent), &[Agent], Err(Agent)),
        (Some(Sandbox), &[Agent, Sandbox], Err(Sandbox)),
    ] {
        let mut observed = Vec::new();
        let result = fence_resources(&mut observed, |observed, resource| async move {
            observed.push(resource);
            if refusal == Some(resource) {
                Err(resource)
            } else {
                Ok(observed)
            }
        })
        .await;
        assert_eq!(result, outcome);
        assert_eq!(observed, expected);
    }
}
