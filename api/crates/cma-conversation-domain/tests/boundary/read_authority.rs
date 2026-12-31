use cma_conversation_domain::read_authority::{
    held_stream_serves, held_target_is_current, read_is_personal, response_audience, HeldTarget,
    ResponseAudience,
};

#[test]
fn only_the_owner_reads_personally() {
    for sandbox in [false, true] {
        assert!(read_is_personal(false, Some(true), sandbox));
        assert!(!read_is_personal(false, Some(false), sandbox));
        assert_eq!(read_is_personal(false, None, sandbox), sandbox);
        for policy in [None, Some(false), Some(true)] {
            assert!(!read_is_personal(true, policy, sandbox));
        }
    }
}

#[test]
fn each_reader_gets_one_view() {
    assert_eq!(response_audience(true, false), ResponseAudience::Personal);
    assert_eq!(response_audience(true, true), ResponseAudience::Personal);
    assert_eq!(response_audience(false, true), ResponseAudience::Binding);
    assert_eq!(response_audience(false, false), ResponseAudience::Shared);
}

#[test]
fn a_held_stream_serves_its_own_caller() {
    assert!(held_stream_serves(true, true, None));
    assert!(!held_stream_serves(false, true, None));
    assert!(!held_stream_serves(true, false, None));
    assert!(!held_stream_serves(true, true, Some(0)));
}

#[test]
fn any_changed_record_ends_a_held_read() {
    for bits in 0..32u8 {
        let [agent, conversation, worktree, workspace, sandbox] =
            [1, 2, 4, 8, 16].map(|bit| bits & bit != 0);
        let target = HeldTarget {
            agent,
            conversation,
            worktree,
            workspace,
            sandbox,
        };
        assert_eq!(held_target_is_current(target), bits == 31);
    }
}
