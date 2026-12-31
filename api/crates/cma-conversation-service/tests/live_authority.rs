use std::cell::RefCell;

use cma_conversation_service::{
    live_authority::{
        publish_verified, staged_candidate, validate_authority, AuthorityWatermark,
        LiveAgentRegistryError,
    },
    live_recovery::LiveAgentAttachmentIdentity,
    live_recovery_selection::StagingOwner,
};
use layer2_core::AgentId;

fn lost_receipt() -> LiveAgentAttachmentIdentity {
    LiveAgentAttachmentIdentity {
        agent_id: AgentId("retained-agent".into()),
        conversation_id: "retained-conversation".into(),
        runtime_generation: 4,
        authority_fence: 8,
        nonce: 12,
    }
}

#[test]
fn exact_recorder_loss_is_distinct_from_an_equal_control_fence() {
    let mut watermark = AuthorityWatermark::default();
    assert_eq!(
        validate_authority(None, 0, 8),
        Err(LiveAgentRegistryError::StaleGeneration)
    );
    watermark.accept(4, 8);
    assert_eq!(validate_authority(Some(&watermark), 4, 8), Ok(()));

    let mut wrong_receipt = lost_receipt();
    wrong_receipt.authority_fence = 7;
    watermark.fence_lost_recording(&wrong_receipt);
    assert!(!watermark.fenced);

    watermark.fence_lost_recording(&lost_receipt());
    assert!(watermark.lost_recording_matches(("retained-conversation", 4, 8)));
    assert!(!watermark.lost_recording_matches(("different", 4, 8)));
    assert_eq!(
        validate_authority(Some(&watermark), 4, 8),
        Err(LiveAgentRegistryError::StaleGeneration)
    );

    assert!(!watermark.fence(3, u64::MAX));
    assert!(watermark.lost_recording_matches(("retained-conversation", 4, 8)));
    assert!(watermark.fence(4, 8));
    watermark.fence_lost_recording(&lost_receipt());
    assert!(!watermark.lost_recording_matches(("retained-conversation", 4, 8)));
    assert_eq!(
        validate_authority(Some(&watermark), 4, 8),
        Err(LiveAgentRegistryError::StaleGeneration)
    );
    watermark.accept(5, 1);
    assert_eq!(
        (
            watermark.runtime_generation,
            watermark.authority_fence,
            watermark.fenced
        ),
        (5, 1, false)
    );
}

#[test]
fn only_successful_exact_recovery_clears_the_recorder_mark() {
    let mut watermark = AuthorityWatermark::default();
    watermark.accept(4, 8);
    watermark.fence_lost_recording(&lost_receipt());
    let mut state = Some(watermark);
    let current = ("retained-conversation", 4, 8);
    fn read_watermark(state: &mut Option<AuthorityWatermark>) -> Option<&mut AuthorityWatermark> {
        state.as_mut()
    }

    assert_eq!(
        publish_verified(&mut state, ("different", 4, 8), read_watermark, |_| {
            panic!("a stale publication must not start")
        }),
        Err::<(), _>(LiveAgentRegistryError::StaleGeneration)
    );
    let failed = publish_verified(&mut state, current, read_watermark, |_| {
        Err::<(), _>(LiveAgentRegistryError::NotAttached)
    });
    assert_eq!(failed, Err(LiveAgentRegistryError::NotAttached));
    assert!(read_watermark(&mut state)
        .unwrap()
        .lost_recording_matches(current));

    assert_eq!(
        publish_verified(&mut state, current, read_watermark, |state| {
            assert!(read_watermark(state)
                .unwrap()
                .lost_recording_matches(current));
            Ok("original receipt")
        }),
        Ok("original receipt")
    );
    let stored = state.as_ref().unwrap();
    assert!(!stored.lost_recording_matches(current));
    assert_eq!(
        (
            stored.runtime_generation,
            stored.authority_fence,
            stored.fenced
        ),
        (4, 8, false)
    );
}

#[test]
fn staging_checks_the_ordered_targets_before_observing_each_owner() {
    #[derive(Debug, PartialEq, Eq)]
    struct Entry(&'static str, (&'static str, u64, u64), StagingOwner);
    let trace = RefCell::new(Vec::new());
    let target = |entry: &Entry| entry.1;
    let manager = |entry: &Entry| {
        trace.borrow_mut().push(entry.0);
        entry.2
    };
    let requested = ("retained", 4, 8);
    let staged = Entry("staged", requested, StagingOwner::Local);
    let published = Entry("published", requested, StagingOwner::Unavailable);
    assert_eq!(
        staged_candidate(requested, true, [&staged, &published], target, manager),
        Ok(Some(&staged))
    );
    assert_eq!(trace.replace(Vec::new()), ["staged"]);

    let old = Entry("older", ("retained", 4, 7), StagingOwner::Local);
    assert_eq!(
        staged_candidate(requested, true, [&old, &published], target, manager),
        Err(LiveAgentRegistryError::StaleGeneration)
    );
    assert_eq!(trace.replace(Vec::new()), ["published"]);
    let wrong = Entry("foreign", ("foreign", 4, 8), StagingOwner::Local);
    assert_eq!(
        staged_candidate(requested, true, [&wrong, &staged], target, manager),
        Err(LiveAgentRegistryError::ConversationMismatch)
    );
    assert!(trace.into_inner().is_empty());
}
