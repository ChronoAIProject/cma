#[test]
fn reconnect_selects_the_retained_writer() {
    use cma_conversation_service::live_recovery_selection::{
        reconnect_source, reconnect_target_matches, ConnectionEnd,
    };

    assert_eq!(reconnect_source(Some(true)), Some(ConnectionEnd::Recorder));
    assert_eq!(reconnect_source(Some(false)), None);
    assert_eq!(reconnect_source(None), Some(ConnectionEnd::ReconnectRequest));
    assert!(reconnect_target_matches(("active", 3), ("active", 3)));
    assert!(!reconnect_target_matches(("active", 3), ("retired", 3)));
    assert!(!reconnect_target_matches(("active", 3), ("active", 4)));
}

#[test]
fn recovery_retains_only_its_exact_attachment_and_owner() {
    use cma_conversation_service::live_recovery_selection::{
        live_recovery_attachment, live_recovery_watermark, AttachmentIdentity, AttachmentSlot,
    };

    let original = AttachmentIdentity { conversation: "live", generation: 3, fence: 4, nonce: 5 };
    let published = AttachmentSlot::Published { visible: true };
    assert!(live_recovery_attachment(original, original, published));
    assert!(live_recovery_attachment(original, original, AttachmentSlot::Receipt));
    for replacement in [
        AttachmentIdentity { conversation: "retired", ..original },
        AttachmentIdentity { generation: 4, ..original },
        AttachmentIdentity { fence: 5, ..original },
        AttachmentIdentity { nonce: 6, ..original },
    ] {
        assert!(!live_recovery_attachment(original, replacement, published));
        assert!(!live_recovery_attachment(original, replacement, AttachmentSlot::Receipt));
    }
    assert!(!live_recovery_attachment(
        original,
        original,
        AttachmentSlot::Published { visible: false }
    ));
    assert!(live_recovery_attachment(
        original,
        original,
        AttachmentSlot::Staged { activated: false }
    ));
    assert!(!live_recovery_attachment(
        original,
        original,
        AttachmentSlot::Staged { activated: true }
    ));
    assert!(live_recovery_watermark(3, 4, Some((3, 4, false))));
    assert!(!live_recovery_watermark(3, 4, Some((3, 4, true))));
    assert!(!live_recovery_watermark(3, 4, Some((4, 4, false))));
    assert!(!live_recovery_watermark(3, 4, Some((3, 5, false))));
    assert!(!live_recovery_watermark(3, 4, None));
}

#[test]
fn registry_watermarks_preserve_generation_precedence() {
    use cma_conversation_service::live_recovery_selection::{
        registry_authority_admitted, registry_watermark_order, RegistryWatermarkOrder,
    };

    assert_eq!(registry_watermark_order((3, 1), (2, 99)), RegistryWatermarkOrder::Newer);
    assert_eq!(registry_watermark_order((2, 99), (3, 1)), RegistryWatermarkOrder::Older);
    assert_eq!(registry_watermark_order((3, 1), (3, 1)), RegistryWatermarkOrder::Same);
    assert_eq!(registry_watermark_order((3, 1), (3, 2)), RegistryWatermarkOrder::Older);
    assert!(registry_authority_admitted((3, 4), None));
    assert!(!registry_authority_admitted((3, 0), None));
    assert!(!registry_authority_admitted((0, 4), None));
    assert!(!registry_authority_admitted((3, 4), Some((3, 4, true))));
    assert!(registry_authority_admitted((3, 4), Some((3, 4, false))));
    assert!(registry_authority_admitted((4, 1), Some((3, 4, true))));
    assert!(!registry_authority_admitted((3, 3), Some((3, 4, false))));
}

#[test]
fn publication_recovery_requires_the_original_fence() {
    use cma_conversation_service::live_recovery_selection::{lost_recording, publication_lost};

    let expected = ("live", 3, 4);
    assert!(lost_recording(expected, (Some("live"), 3, 4, true)));
    for watermark in [
        (None, 3, 4, true),
        (Some("other"), 3, 4, true),
        (Some("live"), 4, 4, true),
        (Some("live"), 3, 5, true),
        (Some("live"), 3, 4, false),
    ] {
        assert!(!lost_recording(expected, watermark));
    }

    let authority = (3, 4);
    let fenced = Some((3, 4, true));
    assert!(publication_lost(false, false, authority, fenced));
    assert!(!publication_lost(true, false, authority, fenced));
    assert!(!publication_lost(false, true, authority, fenced));
    assert!(!publication_lost(false, false, authority, Some((3, 5, true))));
    assert!(!publication_lost(false, false, authority, Some((3, 4, false))));
    assert!(!publication_lost(false, false, authority, None));
}

#[test]
fn registry_replacement_and_removal_preserve_fence_order() {
    use cma_conversation_service::live_recovery_selection::{
        registry_remove_fenced, registry_replacement, RegistryReplacement,
    };

    let retained = ("old", 3, 5);
    assert_eq!(registry_replacement(("new", 3, 4), retained), RegistryReplacement::Stale);
    assert_eq!(registry_replacement(("new", 3, 5), retained), RegistryReplacement::ConversationMismatch);
    assert_eq!(registry_replacement(("old", 3, 5), retained), RegistryReplacement::Allowed);
    assert_eq!(registry_replacement(("new", 4, 1), retained), RegistryReplacement::Allowed);

    assert!(!registry_remove_fenced((3, 4), Some(2), 4));
    assert!(registry_remove_fenced((3, 4), Some(3), 4));
    assert!(registry_remove_fenced((3, 4), None, 5));
    assert!(!registry_remove_fenced((3, 5), None, 4));
}

#[test]
fn published_writers_keep_their_exact_runtime() {
    use cma_conversation_service::live_recovery_selection::{
        published_connection_identity, published_target_available,
    };

    assert!(published_connection_identity("live", "live", true));
    assert!(!published_connection_identity("live", "live", false));
    assert!(!published_connection_identity("live", "retired", true));

    let target = ("live", 3);
    assert!(published_target_available(target, target, true, true));
    assert!(!published_target_available(target, target, true, false));
    assert!(!published_target_available(target, target, false, true));
    assert!(!published_target_available(target, ("live", 4), true, true));
    assert!(!published_target_available(target, ("retired", 3), true, true));
}
#[test]
fn existing_writer_resolves_before_staging() {
    use cma_conversation_service::live_recovery_selection::{
        existing_publication, ExistingPublication,
    };

    assert_eq!(existing_publication(Some(true)), ExistingPublication::Active);
    assert_eq!(existing_publication(Some(false)), ExistingPublication::Closed);
    assert_eq!(existing_publication(None), ExistingPublication::InspectStaged);
}

#[test]
fn staging_requires_open_input_and_unfinished_task() {
    use cma_conversation_service::live_recovery_selection::staged_publication_ready;

    assert!(staged_publication_ready(false, Some(false)));
    assert!(!staged_publication_ready(false, Some(true)));
    assert!(!staged_publication_ready(false, None));
    assert!(!staged_publication_ready(true, Some(false)));
    assert!(!staged_publication_ready(true, Some(true)));
    assert!(!staged_publication_ready(true, None));
}

#[test]
fn recovery_reread_requires_all_candidate_fields() {
    use cma_conversation_service::live_recovery_selection::{
        retained_recovery_candidate, RecoveryCandidateFields,
    };

    let retained = RecoveryCandidateFields {
        agent: "agent",
        sandbox: "sandbox",
        conversation: "conversation",
        generation: 1,
        revision: 2,
        eligible: true,
        active_work: false,
        guidance_revision: 3,
        context_eligible: true,
    };
    assert!(retained_recovery_candidate(retained, Some(retained)));
    assert!(!retained_recovery_candidate(retained, None));
    for changed in [
        RecoveryCandidateFields {
            agent: "other-agent",
            ..retained
        },
        RecoveryCandidateFields {
            sandbox: "other-sandbox",
            ..retained
        },
        RecoveryCandidateFields {
            conversation: "replacement",
            ..retained
        },
        RecoveryCandidateFields {
            generation: 2,
            ..retained
        },
        RecoveryCandidateFields {
            revision: 3,
            ..retained
        },
        RecoveryCandidateFields {
            eligible: false,
            ..retained
        },
        RecoveryCandidateFields {
            active_work: true,
            ..retained
        },
        RecoveryCandidateFields {
            guidance_revision: 4,
            ..retained
        },
        RecoveryCandidateFields {
            context_eligible: false,
            ..retained
        },
    ] {
        assert!(!retained_recovery_candidate(retained, Some(changed)));
    }
}

#[test]
fn unresolved_receiver_keeps_exact_trace_labels() {
    use cma_conversation_service::live_recovery_selection::{
        unresolved_receiver, ReceiverObservation::*,
    };

    assert_eq!(unresolved_receiver(Absent { staged: false }), Some("missing_receiver"));
    assert_eq!(unresolved_receiver(Absent { staged: true }), Some("unpublished"));
    assert_eq!(unresolved_receiver(StaleTarget), Some("stale_target"));
    assert_eq!(unresolved_receiver(StaleOwner), Some("stale_owner"));
    for sender_open in [false, true] {
        assert_eq!(
            unresolved_receiver(Retained { published: false, sender_open }),
            Some("unpublished")
        );
    }
    assert_eq!(
        unresolved_receiver(Retained { published: true, sender_open: false }),
        Some("closed_sender")
    );
    assert_eq!(
        unresolved_receiver(Retained { published: true, sender_open: true }),
        None
    );
}

#[test]
fn attachment_demand_prunes_at_the_original_threshold() {
    use cma_conversation_service::live_recovery_selection::prune_attachment_demand;

    assert!(!prune_attachment_demand(0));
    assert!(!prune_attachment_demand(1023));
    assert!(prune_attachment_demand(1024));
    assert!(prune_attachment_demand(1025));
    assert!(prune_attachment_demand(usize::MAX));
}

#[test]
fn durable_recovery_requires_a_newer_and_exact_fence() {
    use cma_conversation_service::live_recovery_selection::durable_recovery_fence;
    assert!(durable_recovery_fence(4, 5, None));
    assert!(durable_recovery_fence(4, 5, Some(5)));
    assert!(!durable_recovery_fence(5, 5, Some(5)));
    assert!(!durable_recovery_fence(4, 6, Some(5)));
    assert!(!durable_recovery_fence(u64::MAX, u64::MAX, None));
}

#[test]
fn retirement_prefers_the_exact_published_receipt() {
    use cma_conversation_service::live_recovery_selection::{
        retirement_action, ConnectionEnd::*, RetirementAction::*,
    };
    assert_eq!(retirement_action(true, true, true, Recorder), FenceRecorder);
    assert_eq!(retirement_action(true, false, true, ReconnectRequest), FenceReconnect);
    assert_eq!(retirement_action(true, true, false, Recorder), RemovePublished);
    assert_eq!(retirement_action(false, true, true, Recorder), RemoveStaged);
    assert_eq!(retirement_action(false, false, true, ReconnectRequest), Keep);
}

#[test]
fn verified_runtime_placement_checks_agent_and_sandbox() {
    use cma_conversation_service::live_recovery_selection::runtime_placement_matches;
    let expected = ("agent", "box");
    assert!(runtime_placement_matches(expected, Some(("agent", "box"))));
    assert!(!runtime_placement_matches(expected, Some(("agent", "foreign"))));
    assert!(!runtime_placement_matches(expected, Some(("foreign", "box"))));
    assert!(!runtime_placement_matches(expected, None));
}

#[test]
fn staged_writer_reuse_keeps_original_authority_precedence() {
    use cma_conversation_service::live_recovery_selection::{
        staging_action, StagingAction::{Insert, Refuse, Reuse}, StagingOwner,
    };
    assert_eq!(staging_action(true, StagingOwner::Local), Reuse);
    assert_eq!(staging_action(false, StagingOwner::Local), Refuse);
    assert_eq!(staging_action(false, StagingOwner::Adopting), Insert);
    assert_eq!(staging_action(true, StagingOwner::Unavailable), Refuse);
    assert_eq!(staging_action(true, StagingOwner::Same { task_finished: Some(false) }), Reuse);
    assert_eq!(staging_action(true, StagingOwner::Same { task_finished: Some(true) }), Insert);
    assert_eq!(staging_action(false, StagingOwner::Same { task_finished: None }), Insert);
    for (former_current, same_token, expected) in [
        (true, false, Refuse),
        (false, true, Refuse),
        (true, true, Refuse),
        (false, false, Insert),
    ] {
        assert_eq!(staging_action(true, StagingOwner::Different { former_current, same_token }), expected);
    }
}
