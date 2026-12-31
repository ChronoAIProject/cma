use cma_runtime::conversation_admission::*;

#[test]
fn conversation_owner_header_contract() {
    assert_eq!(conversation_owner_header::<u8>(None, false), Ok(None));
    assert_eq!(
        conversation_owner_header(Some("one"), false),
        Ok(Some("one"))
    );
    assert_eq!(conversation_owner_header(Some("one"), true), Err(()));
}

#[test]
fn conversation_ack_contract() {
    assert!(conversation_requests_ack(Some("1")));
    for value in [None, Some(""), Some("01"), Some("1 "), Some("true")] {
        assert!(!conversation_requests_ack(value));
    }
}

#[test]
fn dormant_conversation_contract() {
    let retained = DormantConversation {
        boot: "boot",
        operation: "op",
        conversation: "thread",
        agent: "agent",
    };
    let query = ConversationAttachment {
        output_ack: Some("1"),
        challenge: None,
        boot: Some("boot"),
        operation: Some("op"),
        conversation: Some("thread"),
        has_stream: false,
    };
    assert!(dormant_conversation_matches(query, retained, Some("agent")));
    assert!(!dormant_conversation_matches(query, retained, None));
    assert!(!dormant_conversation_matches(
        query,
        retained,
        Some("other")
    ));
    for invalid in [
        ConversationAttachment {
            output_ack: None,
            ..query
        },
        ConversationAttachment {
            challenge: Some("nonce"),
            ..query
        },
        ConversationAttachment {
            boot: Some("previous"),
            ..query
        },
        ConversationAttachment {
            operation: Some("other"),
            ..query
        },
        ConversationAttachment {
            conversation: Some("different"),
            ..query
        },
        ConversationAttachment {
            has_stream: true,
            ..query
        },
    ] {
        assert!(!dormant_conversation_matches(
            invalid,
            retained,
            Some("agent")
        ));
    }
}

#[test]
fn conversation_entry_contract() {
    let exact = (Some("boot"), Some("op"), Some(7u64));
    let empty = (None, None, None);
    let ack = Some("1");
    assert_eq!(
        conversation_entry(exact, "boot", ack, false, true, true),
        ConversationEntry::Reattach {
            operation: "op",
            conversation: 7
        }
    );
    assert_eq!(
        conversation_entry(exact, "previous", ack, false, true, true),
        ConversationEntry::Refuse
    );
    assert_eq!(
        conversation_entry(exact, "boot", ack, true, false, true),
        ConversationEntry::Refuse
    );
    assert_eq!(
        conversation_entry(exact, "boot", None, false, false, true),
        ConversationEntry::Refuse
    );
    assert_eq!(
        conversation_entry(
            (Some("boot"), None, Some(7)),
            "boot",
            ack,
            false,
            false,
            false
        ),
        ConversationEntry::Refuse
    );
    assert_eq!(
        conversation_entry::<u64>(empty, "boot", ack, true, false, true),
        ConversationEntry::WithoutAttachment
    );
    assert_eq!(
        conversation_entry::<u64>(empty, "boot", None, false, false, false),
        ConversationEntry::WithoutAttachment
    );
    assert_eq!(
        conversation_entry::<u64>(empty, "boot", ack, false, false, true),
        ConversationEntry::Refuse
    );
    assert_eq!(
        conversation_entry::<u64>(empty, "boot", ack, true, true, false),
        ConversationEntry::Refuse
    );
}

#[test]
fn conversation_stream_anchor_contract() {
    assert!(conversation_stream_anchor(false, 0));
    assert!(!conversation_stream_anchor(false, 1));
    assert!(conversation_stream_anchor(true, u64::MAX));
}

#[test]
fn conversation_cursor_contract() {
    assert_eq!(conversation_initial_cursor(None), 0);
    assert_eq!(conversation_initial_cursor(Some(7)), 7);
}

#[test]
fn conversation_input_contract() {
    assert_eq!(
        conversation_input_lane(5, true, 5, 2),
        ConversationInput::Acknowledge
    );
    assert_eq!(
        conversation_input_lane(5, false, 5, 2),
        ConversationInput::Unsupported(5)
    );
    assert_eq!(
        conversation_input_lane(2, false, 5, 2),
        ConversationInput::Agent
    );
    assert_eq!(
        conversation_input_lane(9, true, 5, 2),
        ConversationInput::Unsupported(9)
    );
}

#[test]
fn conversation_gap_contract() {
    assert_eq!(conversation_gap_count(0), 0);
    assert_eq!(conversation_gap_count(7), 7);
    assert_eq!(conversation_gap_count(u64::MAX), usize::MAX);
}

#[test]
fn conversation_output_contract() {
    assert_eq!(
        conversation_output_mode(true),
        ConversationOutputMode::Acknowledged
    );
    assert_eq!(
        conversation_output_mode(false),
        ConversationOutputMode::Legacy
    );
}

#[test]
fn conversation_send_contract() {
    assert_eq!(conversation_send_mode(true), ConversationSendMode::Bounded);
    assert_eq!(conversation_send_mode(false), ConversationSendMode::Direct);
}

#[test]
fn conversation_reattachment_contract() {
    use ConversationReattachment::*;
    assert_eq!(conversation_reattachment::<_, u64>(Ok(("first", 0)), false), Attach("first"));
    assert_eq!(conversation_reattachment::<_, u64>(Ok(("later", 1)), true), Attach("later"));
    assert_eq!(conversation_reattachment::<_, u64>(Ok(("later", 1)), false), StreamRequired);
    assert_eq!(conversation_reattachment::<u64, _>(Err("refused"), true), Refuse("refused"));
}

#[test]
fn conversation_snapshot_contract() {
    assert_eq!(conversation_snapshot::<u64>(Ok(7)), ConversationSnapshot::Replay(7));
    assert_eq!(conversation_snapshot::<u64>(Err(19)), ConversationSnapshot::SendGapAndClose(19));
}

#[test]
fn conversation_broadcast_contract() {
    assert_eq!(
        conversation_broadcast(ConversationBroadcast::Received("frame")),
        ConversationBroadcastStep::Send("frame"),
    );
    assert_eq!(
        conversation_broadcast::<u64>(ConversationBroadcast::Lagged(19)),
        ConversationBroadcastStep::SendGap(19),
    );
    assert_eq!(
        conversation_broadcast::<u64>(ConversationBroadcast::Closed),
        ConversationBroadcastStep::Close,
    );
}

#[test]
fn conversation_send_deadline_contract() {
    use ConversationDeadline::*;
    assert_eq!(conversation_send_deadline(None, 20), SendLimit);
    assert_eq!(conversation_send_deadline(Some(None), 20), Owner);
    assert_eq!(conversation_send_deadline(Some(Some(19)), 20), Owner);
    assert_eq!(conversation_send_deadline(Some(Some(20)), 20), SendLimit);
    assert_eq!(conversation_send_deadline(Some(Some(21)), 20), SendLimit);
}

#[test]
fn conversation_send_completed_contract() {
    assert!(conversation_send_completed(Ok(Ok(()))));
    assert!(!conversation_send_completed(Ok(Err(()))));
    assert!(!conversation_send_completed(Err(())));
}
