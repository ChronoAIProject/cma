use cma_sandbox_adapter::hosted_link_registration_policy::*;

#[test]
fn registered_epochs_and_receipts_must_match() {
    assert!(link_unseen_orders_match([(1, 2), (3, 4)], [(1, 2), (3, 4)]));
    assert!(!link_unseen_orders_match(
        [(1, 2), (3, 4)],
        [(1, 2), (3, 5)]
    ));
    assert!(!link_unseen_orders_match(
        [(1, 2), (3, 4)],
        [(2, 2), (3, 4)]
    ));
    assert!(link_retained_receipt_allowed(true, 4, 4));
    assert!(!link_retained_receipt_allowed(false, 4, 4));
    assert!(!link_retained_receipt_allowed(true, 4, 3));
    assert!(matches!(
        link_registration_route((1, 2), (1, 3), Some(7), 8),
        RegistrationRoute::Refuse
    ));
    assert!(matches!(
        link_registration_route((1, 2), (1, 2), Some(7), 8),
        RegistrationRoute::Verify(7)
    ));
    assert!(matches!(
        link_registration_route((1, 2), (1, 2), None::<u64>, 8),
        RegistrationRoute::Existing(8)
    ));
    assert_eq!(next_link_id(0), 1);
    assert_eq!(next_link_id(u64::MAX), 1);
    assert_eq!(next_link_id(7), 8);
    assert!(link_registration_cleanup_matches(Some(7), 7));
    assert!(!link_registration_cleanup_matches(Some(8), 7));
    assert!(!link_registration_cleanup_matches(None, 7));
}

#[test]
fn actual_receipt_publication_refuses_displaced_orders_and_streams() {
    use cma_runtime_wire::{runtime::RuntimeHandle, AgentSlot, ConversationId};
    use cma_sandbox_adapter::{
        hosted_attachment_order::{AttachmentOrder, AttachmentReceipt},
        hosted_control_values::HostedAttachmentIdentity,
        hosted_link_registration::{publish_verified, VerifiedAttachment},
    };
    use std::{
        collections::BTreeMap,
        sync::{Arc, OnceLock},
    };

    let key = (RuntimeHandle::new("runtime"), AgentSlot::new("agent"));
    let stream = Arc::new(OnceLock::new());
    let identity = HostedAttachmentIdentity {
        runtime: key.0.clone(),
        slot: key.1.clone(),
        authority_fence: 7,
        boot_id: "boot".into(),
        rt_op_id: "original".into(),
        conversation_id: ConversationId::new("conversation"),
        stream_id: None,
    };
    let receipt = |stream: Arc<OnceLock<uuid::Uuid>>, fence| AttachmentReceipt {
        stream,
        identity: HostedAttachmentIdentity {
            authority_fence: fence,
            ..identity.clone()
        },
    };
    let mut orders = BTreeMap::from([(key.clone(), AttachmentOrder::default())]);
    let mut receipts = BTreeMap::from([(key.clone(), receipt(stream.clone(), 7))]);
    let probe = |stream, fence, unseen_at| VerifiedAttachment {
        receipt: receipt(stream, fence),
        unseen_at,
    };

    let displaced = probe(Arc::new(OnceLock::new()), 8, Some([(0, 0), (0, 1)]));
    assert!(publish_verified(&key, &mut orders, &mut receipts, displaced).is_err());
    let wrong_stream = probe(Arc::new(OnceLock::new()), 8, None);
    assert!(publish_verified(&key, &mut orders, &mut receipts, wrong_stream).is_err());
    let stale_fence = probe(stream.clone(), 6, None);
    assert!(publish_verified(&key, &mut orders, &mut receipts, stale_fence).is_err());
    assert_eq!(receipts[&key].identity, identity);
    assert!(Arc::ptr_eq(&receipts[&key].stream, &stream));
    let fresh = Arc::new(OnceLock::new());
    let exact = probe(fresh.clone(), 8, Some([(0, 0), (0, 0)]));
    assert_eq!(
        publish_verified(&key, &mut orders, &mut receipts, exact),
        Ok(None)
    );
    assert_eq!(receipts[&key].identity.authority_fence, 8);
    assert!(Arc::ptr_eq(&receipts[&key].stream, &fresh));
}
