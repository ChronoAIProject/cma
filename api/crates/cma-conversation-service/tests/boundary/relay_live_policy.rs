use cma_conversation_service::relay_live_policy::{
    live_admission_reply, live_control_query, live_follow_interrupt, live_fragment_allowed,
    live_frame_delimiter, live_frame_room, live_lag_shape, live_local_delivery,
    live_observation_scope, live_owner_is_local, live_peer_chunk, live_peer_open, live_peer_reply,
    live_read_scope, live_renewal_deadline, live_retirement_exit, live_retirement_notice,
    live_retirement_shape, LiveExit, LiveLaneAction, LiveLaneObservation, LivePeerChunk,
    LivePeerOpen, LivePeerReply, LiveReadScope, LIVE_CONTROL,
};

#[test]
fn keeps_exact_agent_admission_and_observation() {
    assert_eq!(
        live_read_scope("agent-a", None),
        LiveReadScope::AcquireObserver
    );
    assert_eq!(
        live_read_scope("agent-a", Some("agent-a")),
        LiveReadScope::CheckObservation
    );
    assert_eq!(
        live_read_scope("agent-a", Some("agent-b")),
        LiveReadScope::Refuse
    );
    assert!(live_observation_scope("agent-a", Some("agent-a")));
    assert!(!live_observation_scope("agent-a", Some("agent-b")));
    assert!(!live_observation_scope("agent-a", None));
}

#[test]
fn retains_2xx_capacity_and_other_refusals() {
    assert_eq!(live_peer_reply(199), LivePeerReply::Unavailable);
    assert_eq!(live_peer_reply(200), LivePeerReply::Accepted);
    assert_eq!(live_peer_reply(299), LivePeerReply::Accepted);
    assert_eq!(live_peer_reply(300), LivePeerReply::Unavailable);
    assert_eq!(live_peer_reply(429), LivePeerReply::Capacity);
    assert_eq!(live_peer_reply(503), LivePeerReply::Unavailable);
}

#[test]
fn requires_the_exact_control_query() {
    assert_eq!(LIVE_CONTROL, "live_control=1");
    assert!(live_control_query(Some("live_control=1")));
    assert!(!live_control_query(Some("live_control=0")));
    assert!(!live_control_query(Some("live_control=1&extra=1")));
    assert!(!live_control_query(None));
}

#[test]
fn requires_exact_fragment_agent_and_16_kib_limit() {
    assert!(live_fragment_allowed("agent-a", "agent-a", 16384));
    assert!(!live_fragment_allowed("agent-a", "agent-a", 16385));
    assert!(!live_fragment_allowed("agent-a", "agent-b", 0));
}

#[test]
fn reserves_one_delimiter_byte() {
    assert!(live_frame_room(131071, 131072));
    assert!(!live_frame_room(131072, 131072));
    assert!(!live_frame_room(131073, 131072));
}

#[test]
fn keeps_retirement_terminal_and_dataless() {
    assert!(live_retirement_shape(false, false, 0, 1));
    assert!(live_retirement_shape(false, false, 4, 5));
    assert!(!live_retirement_shape(false, false, 4, 6));
    assert!(!live_retirement_shape(false, false, usize::MAX, 0));
    assert!(!live_retirement_shape(true, false, 4, 5));
    assert!(!live_retirement_shape(false, true, 4, 5));
}

#[test]
fn requires_positive_lag_without_ordinary_data() {
    assert!(live_lag_shape(false, false, 1));
    assert!(live_lag_shape(false, false, u64::MAX));
    assert!(!live_lag_shape(false, false, 0));
    assert!(!live_lag_shape(true, false, 1));
    assert!(!live_lag_shape(false, true, 1));
}

#[test]
fn keeps_original_chunk_and_exact_receive_exit() {
    use LivePeerChunk::*;

    assert_eq!(
        live_peer_chunk::<_, (), ()>(Ok(Some(Ok("original"))), true),
        Data("original")
    );
    assert_eq!(live_peer_chunk::<u64, (), ()>(Ok(None), false), End);
    assert_eq!(live_peer_chunk::<u64, (), ()>(Ok(None), true), PartialFrame);
    assert_eq!(
        live_peer_chunk::<u64, (), ()>(Ok(Some(Err(()))), false),
        Transport
    );
    assert_eq!(live_peer_chunk::<u64, (), ()>(Err(()), true), Timeout);
}

#[test]
fn keeps_the_exact_local_instance() {
    assert!(live_owner_is_local("instance-a", "instance-a"));
    assert!(!live_owner_is_local("instance-a", "instance-b"));
    assert!(!live_owner_is_local("instance-a", " instance-a"));
}

#[test]
fn requires_clean_retirement_for_interruption_and_control() {
    use LiveExit::*;

    assert_eq!(live_retirement_exit(true), CleanRetirement);
    assert_eq!(live_retirement_exit(false), BufferedRetirement);
    assert!(live_follow_interrupt(CleanRetirement));
    assert!(!live_follow_interrupt(BufferedRetirement));
    assert!(!live_follow_interrupt(PeerTransport));
    assert!(live_retirement_notice(true, CleanRetirement));
    assert!(!live_retirement_notice(false, CleanRetirement));
    assert!(!live_retirement_notice(true, BufferedRetirement));
}

#[test]
fn keeps_the_original_sender_and_reply() {
    assert_eq!(
        live_admission_reply(Some("first"), Err::<(), _>("capacity")),
        Some(("first", Err("capacity")))
    );
    assert_eq!(
        live_admission_reply(None::<&str>, Ok::<_, ()>("ready")),
        None
    );
}

#[test]
fn keeps_current_delivery_and_gates_loss_controls() {
    use LiveLaneAction as Apply;
    use LiveLaneObservation as Seen;

    assert_eq!(
        live_local_delivery(Seen::Current("live"), false),
        Apply::Publish("live")
    );
    assert_eq!(live_local_delivery::<&str>(Seen::Stale, true), Apply::Gap);
    assert_eq!(live_local_delivery::<&str>(Seen::Stale, false), Apply::Stop);
    assert_eq!(
        live_local_delivery::<&str>(Seen::Lagged(80), true),
        Apply::Lagged(80)
    );
    assert_eq!(
        live_local_delivery::<&str>(Seen::Lagged(80), false),
        Apply::Stop
    );
    assert_eq!(live_local_delivery::<&str>(Seen::Closed, true), Apply::Stop);
}

#[test]
fn only_ready_observed_deadlines_renew() {
    assert_eq!(live_renewal_deadline(Some(913_u64), true), Some(913));
    assert_eq!(live_renewal_deadline(Some(913_u64), false), None);
    assert_eq!(live_renewal_deadline(None::<u64>, true), None);
}

#[test]
fn accepts_only_line_feed_as_a_frame_delimiter() {
    assert!(live_frame_delimiter(10));
    assert!(!live_frame_delimiter(13));
    assert!(!live_frame_delimiter(0));
    assert!(!live_frame_delimiter(255));
}

#[test]
fn keeps_open_response_transport_and_timeout_distinct() {
    use LivePeerOpen::*;

    assert_eq!(
        live_peer_open::<_, (), ()>(Ok(Ok("same response"))),
        Response("same response")
    );
    assert_eq!(live_peer_open::<&str, (), ()>(Ok(Err(()))), Transport);
    assert_eq!(live_peer_open::<&str, (), ()>(Err(())), Timeout);
}
