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
    for replacement in [
        AttachmentIdentity { conversation: "retired", ..original },
        AttachmentIdentity { generation: 4, ..original },
        AttachmentIdentity { fence: 5, ..original },
        AttachmentIdentity { nonce: 6, ..original },
    ] {
        assert!(!live_recovery_attachment(original, replacement, published));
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
