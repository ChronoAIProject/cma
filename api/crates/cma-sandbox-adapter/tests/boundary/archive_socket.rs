use cma_sandbox_adapter::archive_socket_policy::*;

#[test]
fn archive_socket_policy_boundaries() {
    for name in [&b""[..], b".", b"..", b"two/parts", b"one\0part"] {
        assert!(!socket_component_allowed(name));
    }
    assert!(socket_component_allowed(b"socket"));
    assert!(socket_component_allowed(&[0xff, b'.']));

    assert!(socket_parent_is_private(0o040700, 17, 17));
    assert!(!socket_parent_is_private(0o040701, 17, 17));
    assert!(!socket_parent_is_private(0o040700, 17, 18));
    assert!(!socket_parent_is_private(0o100700, 17, 17));
    assert_eq!(socket_next_scratch_attempt(0), Some(1));
    assert_eq!(socket_next_scratch_attempt(7), Some(8));
    assert_eq!(socket_next_scratch_attempt(8), None);
    assert_eq!(socket_next_scratch_attempt(u8::MAX), None);
    assert!(matches!(
        socket_scratch_creation(0, Some(17)),
        ScratchCreate::Made
    ));
    assert!(matches!(
        socket_scratch_creation(-1, Some(17)),
        ScratchCreate::Collision
    ));
    assert!(matches!(
        socket_scratch_creation(-1, Some(13)),
        ScratchCreate::Failed
    ));
    assert!(matches!(
        socket_scratch_creation(-1, None),
        ScratchCreate::Failed
    ));

    assert_eq!(socket_descriptor(0), Some(0));
    assert_eq!(socket_descriptor(17), Some(17));
    assert_eq!(socket_descriptor(-1), None);
    assert!(socket_cleanup_needed(false));
    assert!(!socket_cleanup_needed(true));
    assert!(socket_scratch_unlinked(0, Some(13)));
    assert!(socket_scratch_unlinked(-1, Some(2)));
    assert!(!socket_scratch_unlinked(-1, Some(13)));
    assert!(socket_call_succeeded(0));
    assert!(!socket_call_succeeded(-1));
    assert!(!socket_call_succeeded(1));

    assert!(matches!(socket_fork_branch(-1), ForkedSocket::Failed));
    assert!(matches!(socket_fork_branch(0), ForkedSocket::Child));
    assert!(matches!(socket_fork_branch(17), ForkedSocket::Parent(17)));
    assert_eq!(socket_child_exit_status(0, 0), 0);
    assert_eq!(socket_child_exit_status(-1, 0), 1);
    assert_eq!(socket_child_exit_status(0, -1), 1);
    assert!(matches!(
        socket_wait_result(17, 17, 0, Some(4)),
        SocketWait::Success
    ));
    assert!(matches!(
        socket_wait_result(17, 17, 9, Some(4)),
        SocketWait::Failed
    ));
    assert!(matches!(
        socket_wait_result(17, 17, 256, None),
        SocketWait::Failed
    ));
    assert!(matches!(
        socket_wait_result(17, 18, 0, None),
        SocketWait::Failed
    ));
    assert!(matches!(
        socket_wait_result(17, -1, 0, Some(10)),
        SocketWait::Failed
    ));
    assert!(matches!(
        socket_wait_result(17, -1, 0, Some(4)),
        SocketWait::Retry
    ));
}
