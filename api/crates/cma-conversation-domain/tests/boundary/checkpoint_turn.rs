use cma_conversation_domain::checkpoint_turn_completion;

#[test]
fn terminal_turn_decision_uses_exact_checkpoint_evidence() {
    let reply = (true, true, Some(13));
    for (active_turn, owner_seen) in [
        (None, true),
        (Some(7), true),
        (Some(9), true),
        (Some(8), false),
        (None, false),
    ] {
        assert_eq!(
            checkpoint_turn_completion(8, active_turn, owner_seen, true, 0, reply),
            None,
        );
    }

    for (completed, gap_frames, message, expected) in [
        (true, 0, reply, Some((false, Some((8, 13))))),
        (true, 1, reply, Some((true, None))),
        (true, u64::MAX, reply, Some((true, None))),
        (true, 1, (false, false, None), Some((true, None))),
        (true, 0, (true, false, Some(13)), Some((false, None))),
        (true, 0, (false, true, Some(13)), Some((false, None))),
        (true, 0, (false, false, Some(13)), Some((false, None))),
        (true, 0, (true, true, None), Some((false, Some((8, 0))))),
        (true, 0, (true, true, Some(0)), Some((false, Some((8, 0))))),
        (false, 0, reply, Some((false, None))),
        (false, 1, reply, Some((false, None))),
    ] {
        assert_eq!(
            checkpoint_turn_completion(8, Some(8), true, completed, gap_frames, message),
            expected,
        );
    }
    assert_eq!(
        checkpoint_turn_completion(0, Some(0), true, true, 0, (true, true, Some(u64::MAX))),
        Some((false, Some((0, u64::MAX)))),
    );
    assert_eq!(
        checkpoint_turn_completion(u64::MAX, Some(u64::MAX), true, true, 0, reply),
        Some((false, Some((u64::MAX, 13)))),
    );
}
