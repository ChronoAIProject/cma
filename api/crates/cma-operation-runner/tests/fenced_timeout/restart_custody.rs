use cma_operation_runner::fenced_timeout::restart_custody_rules::*;

#[test]
fn restart_requires_the_exact_predecessor() {
    let current = RestartSource {
        agent: "agent",
        workspace: "workspace",
        worktree: "tree",
        sandbox: "sandbox",
        conversation: Some("conversation"),
        revision: 5,
        generation: Some(7),
        operation: "restart",
        original_fence: 11,
        write_fence: 13,
    };
    let accepted = RestartAcceptance {
        agent: "agent",
        worktree: "tree",
        operation: "restart",
        revision: 4,
        next_incarnation: 8,
        conversation: "conversation",
        predecessor: "stop",
        stop_agent: "agent",
        stop_workspace: "workspace",
        stop_operation: "stop",
        stop_fence: 10,
        stopped_runtime: RestartRuntime {
            sandbox: "sandbox",
            generation: 3,
            home: "home",
            boot: "boot",
        },
        qualified_runtime: None,
    };
    assert!(restart_source_matches(current, accepted));
    assert!(!restart_source_matches(
        current,
        RestartAcceptance {
            stop_fence: 11,
            ..accepted
        }
    ));
    assert!(!restart_source_matches(
        current,
        RestartAcceptance {
            stop_operation: "restart",
            ..accepted
        }
    ));
    assert!(!restart_source_matches(
        current,
        RestartAcceptance {
            conversation: "other",
            ..accepted
        }
    ));
    assert!(!restart_source_matches(
        current,
        RestartAcceptance {
            next_incarnation: 9,
            ..accepted
        }
    ));
    assert!(!restart_source_matches(
        RestartSource {
            generation: Some(u64::MAX),
            ..current
        },
        accepted
    ));
    let later = RestartRuntime {
        generation: 4,
        boot: "next",
        ..accepted.stopped_runtime
    };
    assert!(restart_source_matches(
        current,
        RestartAcceptance {
            qualified_runtime: Some(later),
            ..accepted
        }
    ));
    for invalid in [
        RestartRuntime {
            generation: 3,
            ..later
        },
        RestartRuntime {
            home: "other",
            ..later
        },
        RestartRuntime {
            sandbox: "other",
            ..later
        },
        RestartRuntime {
            boot: "boot",
            ..later
        },
        RestartRuntime { boot: "", ..later },
    ] {
        assert!(!restart_source_matches(
            current,
            RestartAcceptance {
                qualified_runtime: Some(invalid),
                ..accepted
            }
        ));
    }
}

#[test]
fn restart_takeover_retains_origin() {
    assert_eq!(restart_dispatch_fence(11, 13, 12, 11), Some(13));
    assert_eq!(restart_dispatch_fence(11, 13, 11, 11), Some(13));
    assert_eq!(restart_dispatch_fence(11, 13, 13, 11), Some(13));
    assert_eq!(restart_dispatch_fence(11, 13, 10, 11), None);
    assert_eq!(restart_dispatch_fence(11, 13, 14, 11), None);
    assert_eq!(restart_dispatch_fence(11, 13, 12, 12), None);
}

#[test]
fn restart_rollback_uses_the_immediate_successor() {
    assert_eq!(restart_rollback_fence(13), Some(14));
    assert_eq!(restart_rollback_fence(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(restart_rollback_fence(u64::MAX), None);
}
