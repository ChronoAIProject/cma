use crate::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use crate::wire::FencedRequest;
use crate::WorkspaceSource;
use serde_json::json;

fn commands() -> CommandPlan {
    CommandPlan {
        commands: vec!["make tools".into()],
        timeout_seconds: 600,
        total_timeout_seconds: 900,
        output_limit_bytes: 32768,
    }
}

#[test]
fn command_plan_uses_the_exact_v4_execution_fields() {
    assert_eq!(
        serde_json::to_value(commands()).unwrap(),
        json!({
            "commands": ["make tools"],
            "timeout_s": 600,
            "total_timeout_s": 900,
            "output_limit": 32768,
        })
    );
}

#[test]
fn renewed_authority_preserves_the_original_workspace_execution_plan() {
    let original = InitializeWorkspacePayload {
        rt_op_id: "a".repeat(64),
        workspace: WorkspacePlan {
            workspace_id: "workspace-test".into(),
            name: "repo".into(),
            source: WorkspaceSource::Init,
            clone_depth: 1,
            repository_connection_id: None,
        },
        setup: commands(),
    };
    let provenance = MutationProvenance {
        originating_fence: 7,
        runtime: RuntimeIdentity {
            sandbox_id: "sandbox-test".into(),
            generation: 2,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        },
        workspace_id: None,
    };
    let issue = serde_json::to_value(FencedRequest::new_v4(
        7,
        original.clone(),
        provenance.clone(),
    ))
    .unwrap();
    let takeover = serde_json::to_value(FencedRequest::new_v4(8, original, provenance)).unwrap();
    assert_eq!(issue["authority_fence"], 7);
    assert_eq!(takeover["authority_fence"], 8);
    assert_eq!(issue["request"], takeover["request"]);
    assert_eq!(issue["provenance"], takeover["provenance"]);
    assert_eq!(takeover["provenance"]["originating_fence"], 7);
}
