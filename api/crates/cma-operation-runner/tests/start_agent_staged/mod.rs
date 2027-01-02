use cma_operation_runner::fenced_timeout::start_agent_registry::*;
use cma_operation_runner::ownership::OwnerIdentity;

#[test]
fn staged_registry_refuses_older_or_equal_fenced_authority() {
    let mark = RegistryWatermark {
        generation: 3,
        fence: 7,
        fenced: true,
    };
    assert!(!registry_watermark_admits(0, 7, None));
    assert!(!registry_watermark_admits(3, 0, None));
    assert!(!registry_watermark_admits(2, 99, Some(mark)));
    assert!(!registry_watermark_admits(3, 6, Some(mark)));
    assert!(!registry_watermark_admits(3, 7, Some(mark)));
    assert!(registry_watermark_admits(
        3,
        7,
        Some(RegistryWatermark {
            fenced: false,
            ..mark
        })
    ));
    assert!(registry_watermark_admits(3, 8, Some(mark)));
    assert!(registry_watermark_admits(4, 1, Some(mark)));
}

#[test]
fn staged_registry_checks_fence_then_conversation_and_activation_nonce() {
    let attached = RegistryAttachmentTarget {
        conversation: "conversation",
        generation: 3,
        fence: 7,
    };
    let different = RegistryAttachmentTarget {
        conversation: "other",
        ..attached
    };
    let later = RegistryAttachmentTarget {
        fence: 8,
        ..different
    };
    assert_eq!(
        registry_replacement(attached, attached),
        RegistryReplacement::Exact
    );
    assert_eq!(
        registry_replacement(attached, different),
        RegistryReplacement::DifferentConversation
    );
    assert_eq!(
        registry_replacement(later, attached),
        RegistryReplacement::Stale
    );
    assert_eq!(
        registry_replacement(
            attached,
            RegistryAttachmentTarget {
                generation: 4,
                ..different
            }
        ),
        RegistryReplacement::Earlier
    );
    assert!(registry_attachment_matches(attached, attached, 4, 4));
    assert!(!registry_attachment_matches(attached, attached, 4, 5));
    assert!(!registry_attachment_matches(attached, different, 4, 4));
    assert!(!registry_attachment_matches(attached, later, 4, 4));
}

#[test]
fn staged_registry_checks_incoming_then_old_authority_before_reusing() {
    use RegistryRecordingAction::*;
    let identity = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 7,
        protocol: 1,
    };
    let observed = RegistryRecording {
        existing: Some(identity),
        incoming: Some(OwnerIdentity {
            epoch: 8,
            ..identity
        }),
        incoming_current: None,
        existing_current: None,
        same_instance: false,
        reuse_allowed: true,
        recording: None,
    };
    let live = RegistryRecording {
        incoming_current: Some(true),
        ..observed
    };
    assert_eq!(registry_recording_action(observed), ReadIncoming);
    assert_eq!(
        registry_recording_action(RegistryRecording {
            incoming_current: Some(false),
            ..observed
        }),
        Stale
    );
    assert_eq!(registry_recording_action(live), ReadRecording);
    let live = RegistryRecording {
        recording: Some((true, true)),
        ..live
    };
    assert_eq!(registry_recording_action(live), ReadExisting);
    assert_eq!(
        registry_recording_action(RegistryRecording {
            existing_current: Some(true),
            ..live
        }),
        Stale
    );
    assert_eq!(
        registry_recording_action(RegistryRecording {
            existing_current: Some(false),
            ..live
        }),
        Continue
    );
    assert_eq!(
        registry_recording_action(RegistryRecording {
            existing_current: Some(false),
            incoming: Some(identity),
            ..live
        }),
        Stale
    );
    assert_eq!(
        registry_recording_action(RegistryRecording {
            same_instance: true,
            ..live
        }),
        Reuse
    );
    assert_eq!(
        registry_recording_action(RegistryRecording {
            same_instance: true,
            recording: Some((true, false)),
            ..live
        }),
        Continue
    );
}

#[test]
fn staged_registry_requires_the_exact_live_local_owner_before_coordinator_readiness() {
    use RegistryAttachOwner::*;
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 7,
        protocol: 1,
    };
    let select = |member, target, owner, live, ready| {
        registry_attach_owner(member, target, owner, live, ready)
    };
    assert_eq!(select(None, "agent", None, None, None), Unowned);
    assert_eq!(
        select(Some("member"), "agent", None, None, None),
        ReadAuthority
    );
    assert_eq!(
        select(Some("member"), "other", Some(Some(owner)), None, None),
        Stale
    );
    assert_eq!(
        select(Some("member"), "agent", Some(Some(owner)), None, None),
        ReadCurrent
    );
    assert_eq!(
        select(
            Some("member"),
            "agent",
            Some(Some(owner)),
            Some(false),
            Some(true)
        ),
        Stale
    );
    assert_eq!(
        select(Some("member"), "agent", Some(Some(owner)), Some(true), None),
        ReadCoordinator
    );
    assert_eq!(
        select(
            Some("member"),
            "agent",
            Some(Some(owner)),
            Some(true),
            Some(false)
        ),
        Stale
    );
    assert_eq!(
        select(
            Some("member"),
            "agent",
            Some(Some(owner)),
            Some(true),
            Some(true)
        ),
        Owned
    );
}
