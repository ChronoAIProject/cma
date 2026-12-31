use cma_runtime_wire::wire::v4::{
    AgentResourcePlan, PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt,
    PrepareAgentResourcesRequest, PrepareAgentResourcesResponse, PreparedAgentResources,
};
use cma_runtime_wire::{AgentSlot, ConversationId};
use cma_sandbox_adapter::prepared_agent_resources::{
    prepare, validate_receipt, worktree_branch_operation, PreparedResourceRefusal,
};
use serde_json::json;
use std::cell::RefCell;

const HOME: &str = "/fixture";
const OPERATION: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const BASE: &str = "0123456789abcdef0123456789abcdef01234567";

fn plan() -> AgentResourcePlan {
    serde_json::from_value(json!({
        "agent_id": "agent-1",
        "worktree": {"workspace": "repo", "name": "branch"},
        "base": "main"
    }))
    .unwrap()
}

fn receipt() -> PreparedAgentResources {
    serde_json::from_value(json!({
        "agent_id": "agent-1",
        "worktree_path": "/fixture/repo/.worktrees/branch",
        "branch": format!("cma/branch-{OPERATION}"),
        "base_commit": BASE,
        "home": "/fixture/.cma/agents/agent-1/home"
    }))
    .unwrap()
}

#[test]
fn resource_receipt_keeps_path_and_branch_identity() {
    let mut plan = plan();
    let mut receipt = receipt();
    assert!(validate_receipt(HOME, &plan, &receipt, None));
    assert!(validate_receipt(HOME, &plan, &receipt, Some(OPERATION)));
    assert!(!validate_receipt(
        HOME,
        &plan,
        &receipt,
        Some(&"a".repeat(64))
    ));

    let branch = format!("cma/é-{OPERATION}");
    let observed = worktree_branch_operation("é", &branch).unwrap();
    assert_eq!(observed, OPERATION);
    assert_eq!(observed.as_ptr(), branch["cma/é-".len()..].as_ptr());
    assert_eq!(worktree_branch_operation("e", &branch), None);
    assert_eq!(
        worktree_branch_operation("", &format!("cma/-{OPERATION}")),
        Some(OPERATION)
    );
    assert_eq!(
        worktree_branch_operation("branch", &receipt.branch),
        Some(OPERATION)
    );
    for branch in [
        format!("cma/branch_{}", OPERATION),
        format!("cma/branch-{}", OPERATION.to_uppercase()),
        format!("cma/branch-{}0", OPERATION),
        format!("cma/branch-{}", &OPERATION[..63]),
        format!("refs/heads/cma/branch-{OPERATION}"),
    ] {
        assert_eq!(worktree_branch_operation("branch", &branch), None);
    }

    // Keep Rust Path equality, including a redundant separator and dot.
    receipt.worktree_path = "/fixture/repo//.worktrees/./branch".into();
    assert!(validate_receipt(HOME, &plan, &receipt, None));
    receipt.home = "/fixture/.cma/agents/agent-1/other".into();
    assert!(!validate_receipt(HOME, &plan, &receipt, None));
    receipt.home = "/fixture/.cma/agents/agent-1/home".into();
    receipt.agent_id = AgentSlot::new("agent-2");
    assert!(!validate_receipt(HOME, &plan, &receipt, None));
    receipt.agent_id = plan.agent_id.clone();
    receipt.base_commit = OPERATION.into();
    assert!(validate_receipt(HOME, &plan, &receipt, None));
    plan.base = BASE.into();
    assert!(!validate_receipt(HOME, &plan, &receipt, None));
    receipt.base_commit = BASE.into();
    assert!(validate_receipt(HOME, &plan, &receipt, None));
    for commit in [
        BASE[..39].to_owned(),
        format!("{BASE}0"),
        BASE.to_uppercase(),
    ] {
        receipt.base_commit = commit;
        assert!(!validate_receipt(HOME, &plan, &receipt, None));
    }
}

#[tokio::test]
async fn preparation_reports_the_first_receipt_refusal() {
    let request = PrepareAgentResourcesRequest::new(
        7,
        serde_json::from_value::<PrepareAgentResourcesPayload>(json!({
            "rt_op_id": "fixture-op",
            "credential": {"value": "synthetic-only", "custody_generation": 4},
            "resources": plan(),
            "conversation_id": "chat",
            "launch": {"program": "fixture"}
        }))
        .unwrap(),
    );
    let mut response = PrepareAgentResourcesResponse::new(
        6,
        PrepareAgentResourcesReceipt {
            rt_op_id: "fixture-op".into(),
            resources: receipt(),
            conversation_id: ConversationId::new("other"),
            output_stream_id: uuid::Uuid::nil(),
        },
    );
    response.receipt.resources.home = "/fixture/other".into();
    let effects = RefCell::new(Vec::new());
    let drive = async |request: &PrepareAgentResourcesRequest,
                       response: PrepareAgentResourcesResponse| {
        effects.borrow_mut().clear();
        prepare(
            request,
            async {
                effects.borrow_mut().push("target");
                Ok(HOME.to_owned())
            },
            async |observed| {
                assert_eq!(observed, HOME);
                effects.borrow_mut().push("provider");
                Ok(response)
            },
            |error| error,
        )
        .await
    };

    assert_eq!(
        drive(&request, response.clone()).await,
        Err(PreparedResourceRefusal::MutationReceipt)
    );
    assert_eq!(*effects.borrow(), ["target", "provider"]);
    response.authority_fence = request.authority_fence;
    assert_eq!(
        drive(&request, response.clone()).await,
        Err(PreparedResourceRefusal::Resources)
    );
    assert_eq!(*effects.borrow(), ["target", "provider"]);
    response.receipt.resources = receipt();
    assert_eq!(
        drive(&request, response.clone()).await,
        Err(PreparedResourceRefusal::Conversation)
    );
    assert_eq!(*effects.borrow(), ["target", "provider"]);
    for invalid in [" chat".to_owned(), "ch\u{7f}at".to_owned(), "é".repeat(257)] {
        let mut invalid_request = request.clone();
        invalid_request.request.conversation_id = ConversationId::new(invalid);
        response.receipt.conversation_id = invalid_request.request.conversation_id.clone();
        assert_eq!(
            drive(&invalid_request, response.clone()).await,
            Err(PreparedResourceRefusal::Conversation)
        );
    }
    let mut request = request;
    request.request.conversation_id = ConversationId::new("é".repeat(256));
    response.receipt.conversation_id = request.request.conversation_id.clone();
    assert_eq!(
        drive(&request, response.clone()).await,
        Err(PreparedResourceRefusal::OutputStream)
    );
    assert_eq!(*effects.borrow(), ["target", "provider"]);
    response.receipt.output_stream_id = uuid::Uuid::from_u128(1);
    assert_eq!(drive(&request, response.clone()).await, Ok(response));

    let effect_refusal = prepare(
        &request,
        async { Err(PreparedResourceRefusal::Resources) },
        async |_| panic!("target refusal must precede provider send"),
        |error| error,
    )
    .await;
    assert_eq!(effect_refusal, Err(PreparedResourceRefusal::Resources));
}
