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
