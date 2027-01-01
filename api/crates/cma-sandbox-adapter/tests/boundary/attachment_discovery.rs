use cma_sandbox_adapter::hosted_attachment_discovery_policy::*;

#[test]
fn exact_attachment_identity_and_receipt_admission() {
    assert_eq!(
        attachment_supplied_fence("session", "session", 7, 8),
        Some(8)
    );
    assert_eq!(attachment_supplied_fence("session", "session", 0, 8), None);
    assert_eq!(attachment_supplied_fence("session", "other", 7, 8), None);
    assert!(attachment_pending_candidate_allowed(
        "session", "session", 7, 7
    ));
    assert!(!attachment_pending_candidate_allowed(
        "session", "session", 8, 7
    ));
    assert!(matches!(
        attachment_receipt_candidate(Some(7), Some(8), Some((1, 2))),
        ReceiptCandidate::Selected(7)
    ));
    assert!(matches!(
        attachment_receipt_candidate(None, Some(8), None),
        ReceiptCandidate::Selected(8)
    ));
    assert!(matches!(
        attachment_receipt_candidate(None::<u64>, None, None),
        ReceiptCandidate::Unseen
    ));
    assert!(matches!(
        attachment_receipt_candidate(None::<u64>, None, Some((1, 2))),
        ReceiptCandidate::Superseded
    ));
    assert!(attachment_stream_pin_allowed(Some(7), 7));
    assert!(!attachment_stream_pin_allowed(Some(8), 7));
    assert!(attachment_stream_pin_allowed(None, 7));
    let expected = ("runtime", "slot", "session");
    let boot = "b".repeat(32);
    let operation = "c".repeat(64);
    let identity = || AttachmentIdentityRef {
        runtime: expected.0,
        slot: expected.1,
        conversation: expected.2,
        authority_fence: 7,
        boot: &boot,
        operation: &operation,
        stream: Some(1),
    };
    assert!(attachment_identity_allowed(identity(), expected, 7));
    assert!(!attachment_identity_allowed(identity(), expected, 6));
    assert!(!attachment_identity_allowed(
        identity(),
        ("other", expected.1, expected.2),
        7
    ));
    let mut wrong = identity();
    wrong.stream = Some(0);
    assert!(!attachment_identity_allowed(wrong, expected, 7));
    assert!(attachment_previous_receipt_matches(
        "boot",
        "operation",
        "boot",
        "operation"
    ));
    assert!(!attachment_previous_receipt_matches(
        "boot",
        "other",
        "boot",
        "operation"
    ));
}

#[test]
fn forget_and_fault_replay_keep_retained_authority() {
    assert!(attachment_runtime_epoch_matches(Some(7), Some(7)));
    assert!(!attachment_runtime_epoch_matches(Some(8), Some(7)));
    assert!(attachment_forget_issue(None, (1, 2), Some((false, 2))));
    assert!(!attachment_forget_issue(None, (1, 2), Some((true, 2))));
    assert!(!attachment_forget_issue(
        Some((1, 2)),
        (1, 2),
        Some((false, 2))
    ));
    assert!(attachment_forget_slot(0, None, false));
    assert!(!attachment_forget_slot(0, None, true));
    assert!(!attachment_forget_slot(1, None, false));
    assert!(attachment_fault_replay_refused(
        (1, 2),
        Some((1, 2)),
        true,
        None
    ));
    assert!(attachment_fault_replay_refused(
        (1, 2),
        None,
        false,
        Some((1, 2))
    ));
    assert!(!attachment_fault_replay_refused(
        (1, 2),
        Some((1, 3)),
        true,
        None
    ));
    assert_eq!(
        attachment_replayed_order(false, Some((1, 3)), (1, 2), (1, 3)),
        ReplayedReceiptOrder::IgnoreOlder
    );
    assert_eq!(
        attachment_replayed_order(false, Some((1, 3)), (1, 4), (1, 3)),
        ReplayedReceiptOrder::Reject
    );
    assert_eq!(
        attachment_replayed_order(true, Some((1, 3)), (1, 4), (1, 3)),
        ReplayedReceiptOrder::Proceed
    );
    assert!(attachment_pending_order_matches(true, (1, 2), (1, 2)));
    assert!(!attachment_pending_order_matches(false, (1, 2), (1, 2)));
    assert!(attachment_current_order_matches(Some((1, 2)), (1, 2)));
    assert!(!attachment_current_order_matches(None, (1, 2)));
}

#[test]
fn attachment_targets_preserve_all_mutation_tags() {
    use cma_sandbox_adapter::hosted_provider_endpoint_policy::ProviderMutationRoute::*;

    for (route, expected) in [
        (Bootstrap, AttachmentTargets::None),
        (BootstrapPrepared, AttachmentTargets::None),
        (InitializeWorkspace, AttachmentTargets::None),
        (RemoveWorkspace, AttachmentTargets::None),
        (OpenComplete, AttachmentTargets::Single),
        (PurgeSlot("agent"), AttachmentTargets::Single),
        (RestoreAndReopen, AttachmentTargets::Batch),
        (PrepareResources, AttachmentTargets::Single),
        (Restart, AttachmentTargets::Single),
        (Stop, AttachmentTargets::None),
        (InstallSkill, AttachmentTargets::None),
        (RotateCredential, AttachmentTargets::None),
    ] {
        assert_eq!(attachment_mutation_targets(route), expected);
    }
}

#[test]
fn actual_unadmitted_reservation_keeps_retry_and_epoch() {
    use cma_runtime_wire::{
        runtime::RuntimeHandle,
        wire::v4::{
            MutationProvenance, PurgeAgentSlotPayload, PurgeAgentSlotRequest, RuntimeIdentity,
        },
        AgentSlot,
    };
    use cma_sandbox_adapter::{
        hosted_control_values::HostedMutation,
        hosted_provider_discovery::{
            attachment_mutation_plan, forget_unadmitted_attachment, reserve_attachment,
        },
    };
    use std::collections::BTreeMap;

    let handle = RuntimeHandle::new("runtime");
    let slot = AgentSlot::new("agent");
    let key = (handle.clone(), slot.clone());
    let provenance = MutationProvenance {
        originating_fence: 7,
        runtime: RuntimeIdentity {
            sandbox_id: "sandbox".into(),
            generation: 3,
            home_identity: "home".into(),
            boot_id: "boot".into(),
        },
        workspace_id: None,
    };
    let first = HostedMutation::PurgeSlot(PurgeAgentSlotRequest::new(
        7,
        PurgeAgentSlotPayload {
            rt_op_id: "first".into(),
            slot: slot.clone(),
            worktree: None,
        },
    ));
    let mut orders = BTreeMap::new();
    let mut sequence = 0;
    let original = reserve_attachment(
        &mut orders,
        &mut sequence,
        &handle,
        attachment_mutation_plan(&first),
        &provenance,
        "first",
        Some(1),
    )
    .unwrap();
    assert_eq!(original.issued_order(&slot), Some((7, 1)));
    assert_eq!(original.issued_order(&AgentSlot::new("foreign")), None);
    forget_unadmitted_attachment(&mut orders, &handle, &original, Some(2));
    assert!(orders[&key].issued.contains_key(original.operation()));
    forget_unadmitted_attachment(&mut orders, &handle, &original, Some(1));
    assert!(orders.is_empty());
    let original = reserve_attachment(
        &mut orders,
        &mut sequence,
        &handle,
        attachment_mutation_plan(&first),
        &provenance,
        "first",
        Some(1),
    )
    .unwrap();
    let retry = reserve_attachment(
        &mut orders,
        &mut sequence,
        &handle,
        attachment_mutation_plan(&first),
        &provenance,
        "first",
        Some(1),
    )
    .unwrap();
    assert_eq!(retry.issued_order(&slot), original.issued_order(&slot));
    forget_unadmitted_attachment(&mut orders, &handle, &original, Some(1));
    assert!(orders[&key].issued.contains_key(original.operation()));
}

#[test]
fn actual_discovery_rejects_conflicting_receipts_before_reuse() {
    use cma_runtime_wire::{runtime::RuntimeHandle, AgentSlot, ConversationId};
    use cma_sandbox_adapter::{
        hosted_attachment_order::{AttachmentDomain, AttachmentOrder, AttachmentReceipt},
        hosted_control_values::HostedAttachmentIdentity,
        hosted_provider_discovery::{
            select_attachment, validate_selected_attachment, DiscoveryRefusal,
        },
    };
    use std::sync::{Arc, OnceLock};
    use uuid::Uuid;

    let key = (RuntimeHandle::new("runtime"), AgentSlot::new("agent"));
    let stream = Uuid::from_u128(19);
    let identity = HostedAttachmentIdentity {
        runtime: key.0.clone(),
        slot: key.1.clone(),
        authority_fence: 7,
        boot_id: "b".repeat(32),
        rt_op_id: "c".repeat(64),
        conversation_id: ConversationId::new("conversation"),
        stream_id: None,
    };
    let cached = AttachmentReceipt {
        identity: identity.clone(),
        stream: Arc::new(OnceLock::from(stream)),
    };
    let mut orders = AttachmentOrder::default();
    orders.select(AttachmentDomain::Agent);
    let mut wrong = identity.clone();
    wrong.conversation_id = ConversationId::new("foreign");
    assert!(matches!(
        select_attachment(Some(wrong), Some(&orders), Some(&cached), 7, "conversation"),
        Err(DiscoveryRefusal::Identity)
    ));
    assert!(matches!(
        select_attachment(None, Some(&orders), None, 7, "conversation"),
        Err(DiscoveryRefusal::Superseded)
    ));
    let mut wrong = identity.clone();
    wrong.stream_id = Some(Uuid::from_u128(20));
    let selected =
        select_attachment(Some(wrong), Some(&orders), Some(&cached), 7, "conversation").unwrap();
    assert!(matches!(
        validate_selected_attachment(selected, &key, 7, "conversation"),
        Err(DiscoveryRefusal::Stream)
    ));
    let selected = select_attachment(
        Some(identity),
        Some(&orders),
        Some(&cached),
        7,
        "conversation",
    )
    .unwrap();
    let (attached, retained_stream) =
        validate_selected_attachment(selected, &key, 7, "conversation").unwrap();
    assert_eq!(attached.unwrap().stream_id, Some(stream));
    assert!(Arc::ptr_eq(&retained_stream.unwrap(), &cached.stream));
}
