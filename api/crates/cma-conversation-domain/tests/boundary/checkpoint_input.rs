use cma_conversation_domain::checkpoint::input::{
    agent_message_count, is_adjacent_entry, owner_message_target, owner_steering,
    queued_owner_index, steering_successor, take_queued_owner, InputError, OwnerMessageTarget,
    QueuedOwnerMessage,
};

#[test]
fn steering_rejects_wrong_sequence_before_timestamp_and_preserves_bounds() {
    assert!(is_adjacent_entry(None, u64::MAX));
    assert!(is_adjacent_entry(Some(8), 8));
    assert!(!is_adjacent_entry(Some(8), 7));
    assert!(!is_adjacent_entry(Some(8), 9));
    assert_eq!(owner_steering(None, Some("old"), 8, "new"), Ok(false));
    assert_eq!(
        owner_steering(Some(8), Some("old"), 9, "new"),
        Err(InputError::MissingSteeringOwner),
    );
    assert_eq!(
        owner_steering(Some(8), Some("old"), 8, "new"),
        Err(InputError::SteeringTimestampMismatch),
    );
    assert_eq!(
        owner_steering(Some(8), None, 8, "new"),
        Err(InputError::SteeringTimestampMismatch),
    );
    assert_eq!(owner_steering(Some(8), Some("exact"), 8, "exact"), Ok(true));
    assert_eq!(steering_successor(7, 7, true), Ok(8));
    assert_eq!(
        steering_successor(u64::MAX - 1, u64::MAX - 1, true),
        Ok(u64::MAX)
    );
    assert_eq!(
        steering_successor(u64::MAX, u64::MAX, true),
        Err(InputError::SequenceConflict)
    );
    assert_eq!(
        steering_successor(7, u64::MAX, true),
        Err(InputError::InvalidSteeringFence)
    );
    assert_eq!(
        steering_successor(u64::MAX, u64::MAX, false),
        Err(InputError::InvalidSteeringFence)
    );
}

#[test]
fn message_order_preserves_owner_admission_and_saturates_agent_count() {
    use OwnerMessageTarget::{Initial, Queue, Steering};
    assert_eq!(owner_message_target(false, true, 10, true), Ok(Queue));
    assert_eq!(owner_message_target(true, false, 0, false), Ok(Initial));
    assert_eq!(owner_message_target(true, true, 2, true), Ok(Steering));
    assert_eq!(
        owner_message_target(true, true, 0, false),
        Err(InputError::InvalidOwnerMessage)
    );
    assert_eq!(
        owner_message_target(true, false, 1, false),
        Err(InputError::InvalidOwnerMessage)
    );
    assert_eq!(
        agent_message_count(false, true, None, 1),
        Err(InputError::MissingOwnerTurn)
    );
    assert_eq!(
        agent_message_count(true, false, None, 1),
        Err(InputError::MissingOwnerTurn)
    );
    assert_eq!(
        agent_message_count(true, true, Some(4), 1),
        Err(InputError::MissingOwnerTurn)
    );
    assert_eq!(agent_message_count(true, true, None, 0), Ok(1));
    assert_eq!(
        agent_message_count(true, true, None, u64::MAX),
        Ok(u64::MAX)
    );
}

#[test]
fn queued_input_uses_first_match_and_preserves_retained_wire_order() {
    let wire = r#"[{"sequence":9,"content_sha256":"nine","nonempty":true},{"sequence":4,"content_sha256":"first","nonempty":false},{"sequence":12,"content_sha256":"twelve","nonempty":true},{"sequence":4,"content_sha256":"second","nonempty":true}]"#;
    let mut queue: Vec<QueuedOwnerMessage> = serde_json::from_str(wire).unwrap();
    assert_eq!(queued_owner_index(&queue, 4), Some(1));
    assert_eq!(queued_owner_index(&queue, 8), None);
    assert_eq!(take_queued_owner(&mut queue, 8), None);
    assert_eq!(serde_json::to_string(&queue).unwrap(), wire);
    let selected = take_queued_owner(&mut queue, 4).unwrap();
    assert_eq!(
        serde_json::to_string(&selected).unwrap(),
        r#"{"sequence":4,"content_sha256":"first","nonempty":false}"#,
    );
    assert_eq!(
        serde_json::to_string(&queue).unwrap(),
        r#"[{"sequence":9,"content_sha256":"nine","nonempty":true},{"sequence":12,"content_sha256":"twelve","nonempty":true}]"#,
    );
}
