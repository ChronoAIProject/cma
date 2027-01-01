use cma_sandbox_ops::agent_worker::prepared_connection::prepared_ready_targets;
use layer2_core::{
    sandbox::{WarmAgent, WarmWorkspace},
    AgentId, WorkspaceId, WorktreeId,
};

#[test]
fn prepared_targets_keep_exact_order_and_conversation() {
    let member = |id: &str, conversation: Option<&str>| WarmAgent {
        id: AgentId(id.into()),
        worktree_id: WorktreeId(format!("tree-{id}")),
        skills: None,
        conversation_id: conversation.map(str::to_owned),
    };
    let roster = [
        WarmWorkspace {
            id: WorkspaceId("workspace-one".into()),
            resolved_commit: None,
            setup_ready: false,
            agents: vec![
                member("a", Some("recorded")),
                member("omit", Some("")),
                member("b", None),
            ],
        },
        WarmWorkspace {
            id: WorkspaceId("workspace-two".into()),
            resolved_commit: None,
            setup_ready: false,
            agents: vec![member("a", Some("duplicate")), member("c", None)],
        },
    ];
    let actual = |fallback| {
        prepared_ready_targets(&roster, fallback, 73)
            .into_iter()
            .map(|target| {
                (
                    target.agent_id.0,
                    target.conversation_id,
                    target.runtime_generation,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        actual("receipt"),
        [
            ("a".into(), "recorded".into(), 73),
            ("b".into(), "receipt".into(), 73),
            ("a".into(), "duplicate".into(), 73),
            ("c".into(), "receipt".into(), 73),
        ]
    );
    assert_eq!(
        actual(""),
        [
            ("a".into(), "recorded".into(), 73),
            ("a".into(), "duplicate".into(), 73),
        ]
    );
}

#[test]
fn prepared_connection_checks_original_identity_and_fence() {
    use cma_sandbox_ops::agent_worker::prepared_connection_rules::{
        prepared_connection_fenced, prepared_connection_identity_matches,
        PreparedConnectionIdentity,
    };
    let target = PreparedConnectionIdentity {
        sandbox: "sandbox-one",
        conversation: "conversation-one",
        generation: 15,
    };
    assert!(prepared_connection_identity_matches(target, target));
    for observed in [
        PreparedConnectionIdentity {
            sandbox: "other",
            ..target
        },
        PreparedConnectionIdentity {
            conversation: "other",
            ..target
        },
        PreparedConnectionIdentity {
            generation: 16,
            ..target
        },
    ] {
        assert!(!prepared_connection_identity_matches(observed, target));
    }
    assert!(!prepared_connection_fenced(None, 7));
    assert!(!prepared_connection_fenced(Some(6), 7));
    assert!(!prepared_connection_fenced(Some(7), 7));
    assert!(prepared_connection_fenced(Some(8), 7));
}
#[test]
fn prepared_readback_keeps_attachment_and_worktree_fields() {
    use cma_sandbox_domain::status::WorktreeStatus;
    use cma_sandbox_ops::agent_worker::prepared_readback_rules::{
        prepared_attachment_unchanged, prepared_worktree_unchanged, PreparedAttachmentFrame,
        PreparedWorktreeFrame,
    };

    let attachment = || PreparedAttachmentFrame {
        version: 1,
        runtime: "runtime",
        generation: 7,
        boot: "boot",
        operation: "operation",
        fence: 4,
        conversation: "original",
        conversation_generation: 5,
        stream: Some(13),
    };
    assert!(prepared_attachment_unchanged(&attachment(), &attachment()));
    for actual in [
        PreparedAttachmentFrame {
            version: 2,
            ..attachment()
        },
        PreparedAttachmentFrame {
            runtime: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            generation: 8,
            ..attachment()
        },
        PreparedAttachmentFrame {
            boot: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            operation: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            fence: 5,
            ..attachment()
        },
        PreparedAttachmentFrame {
            conversation: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            conversation_generation: 6,
            ..attachment()
        },
        PreparedAttachmentFrame {
            stream: Some(14),
            ..attachment()
        },
        PreparedAttachmentFrame {
            stream: None,
            ..attachment()
        },
    ] {
        assert!(!prepared_attachment_unchanged(&attachment(), &actual));
    }
    let worktree = || PreparedWorktreeFrame {
        id: "tree",
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        name: "wt-1",
        path: "home/tree",
        branch: "branch",
        base_commit: "commit",
        status: WorktreeStatus::Ready,
        agent: Some("agent"),
        revision: 7,
    };
    assert!(prepared_worktree_unchanged(&worktree(), &worktree()));
    for actual in [
        PreparedWorktreeFrame {
            id: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            workspace: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            sandbox: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            owner: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            name: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            path: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            branch: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            base_commit: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            status: WorktreeStatus::Removing,
            ..worktree()
        },
        PreparedWorktreeFrame {
            agent: None,
            ..worktree()
        },
        PreparedWorktreeFrame {
            agent: Some("other"),
            ..worktree()
        },
        PreparedWorktreeFrame {
            revision: 8,
            ..worktree()
        },
    ] {
        assert!(!prepared_worktree_unchanged(&worktree(), &actual));
    }
}
