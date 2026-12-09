use super::*;
use layer3_adapter::wire::{RequestFrame, ResponseFrame, WireOperation};
use layer3_adapter::{AgentSlot, ConversationId, PreparedAgentStatusRequest};

async fn prepare_unowned_slot(
    fixture: &Fixture,
    open_op: &str,
    open_fence: u64,
) -> OpenAgentCompleteResponse {
    let bootstrap = fixture.envelope(
        2,
        1,
        false,
        json!({"rt_op_id": id(101), "install": commands()}),
    );
    let _: BootstrapPreparedRuntimeResponse = fixture
        .receipt(BOOTSTRAP_PREPARED_RUNTIME_PATH, &bootstrap, None)
        .await;

    let initialize = fixture.envelope(
        3,
        1,
        false,
        json!({
            "rt_op_id": id(102),
            "workspace": {
                "workspace_id": WORKSPACE,
                "name": "workspace",
                "source": {"type": "init"},
                "clone_depth": 1
            },
            "setup": commands()
        }),
    );
    let initialized: InitializeWorkspaceResponse = fixture
        .receipt(INITIALIZE_WORKSPACE_PATH, &initialize, None)
        .await;

    let open = fixture.envelope(
        open_fence,
        1,
        true,
        json!({
            "rt_op_id": open_op,
            "resources": {
                "agent_id": SLOT,
                "worktree": {"workspace": "workspace", "name": SLOT},
                "base": initialized.receipt.workspace.resolved_commit
            },
            "launch": agent_launch()
        }),
    );
    fixture.receipt(OPEN_AGENT_COMPLETE_PATH, &open, None).await
}

async fn post_prepared_status(
    client: &reqwest::Client,
    fixture: &Fixture,
    request: &PreparedAgentStatusRequest,
) -> ResponseFrame {
    let response = client
        .post(format!("http://{}/runtime/control", fixture.address))
        .header("x-cma-runtime-token", &fixture.token)
        .json(&RequestFrame::PreparedAgentStatus(request.clone()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

fn status_request(
    fixture: &Fixture,
    open_op: &str,
    conversation: &ConversationId,
    authority_fence: u64,
) -> PreparedAgentStatusRequest {
    PreparedAgentStatusRequest {
        sandbox_id: fixture.runtime.sandbox_id.clone(),
        generation: fixture.runtime.generation,
        home_identity: fixture.runtime.home_identity.clone(),
        boot_id: fixture.runtime.boot_id.clone(),
        workspace_id: WORKSPACE.into(),
        slot: AgentSlot::new(SLOT),
        open_rt_op_id: open_op.into(),
        conversation_id: conversation.clone(),
        authority_fence,
    }
}

fn assert_rejected(frame: ResponseFrame, expected_code: &str, label: &str) {
    let ResponseFrame::Failure(failure) = frame else {
        panic!("{label}: expected typed failure {expected_code}, got {frame:?}");
    };
    assert_eq!(
        failure.operation,
        WireOperation::PreparedAgentStatus,
        "{label}"
    );
    assert!(!failure.retryable, "{label}: expected terminal rejection");
    assert_eq!(failure.code, expected_code, "{label}");
}

#[tokio::test]
async fn prepared_agent_status_works_across_cold_clients_is_readonly_and_rejects_mismatches() {
    let (fixture, supervisor) = Fixture::new_with_supervisor().await;
    let open_op = id(103);
    let opened = prepare_unowned_slot(&fixture, &open_op, 4).await;
    let conversation = &opened.receipt.conversation_id;

    // Same-client check succeeds without Agent transport ownership or WebSocket receipts.
    let same_req = status_request(&fixture, &open_op, conversation, 4);
    let ResponseFrame::PreparedAgentStatus(same_reply) =
        post_prepared_status(&fixture.client, &fixture, &same_req).await
    else {
        panic!("expected prepared agent status on same client");
    };
    same_reply.validate_for(&same_req).unwrap();

    // Brand-new cold HTTP client (cross-AM replica, zero cached receipts or owner headers)
    // succeeds identically across increasing preparation lease fences.
    let cross_am_client = reqwest::Client::new();
    for fence in [5, 10] {
        let req = status_request(&fixture, &open_op, conversation, fence);
        let ResponseFrame::PreparedAgentStatus(reply) =
            post_prepared_status(&cross_am_client, &fixture, &req).await
        else {
            panic!("expected prepared agent status on cold cross-AM client at fence {fence}");
        };
        reply.validate_for(&req).unwrap();
    }

    // Read-only proof: checking at fence 10 did not advance the slot's recorded mutation fence,
    // so replaying open_agent_complete at fence 5 still succeeds.
    let replay_open = fixture.envelope(
        5,
        1,
        true,
        json!({
            "rt_op_id": open_op,
            "resources": {
                "agent_id": SLOT,
                "worktree": {"workspace": "workspace", "name": SLOT},
                "base": opened.receipt.resources.base_commit
            },
            "launch": agent_launch()
        }),
    );
    let replayed: OpenAgentCompleteResponse = fixture
        .receipt(OPEN_AGENT_COMPLETE_PATH, &replay_open, None)
        .await;
    assert!(opened.receipt.provider_wait_ms.is_some());
    assert_eq!(replayed.receipt.provider_wait_ms, None);
    assert_eq!(replayed.authority_fence, 5);

    // Every stale/mismatched dimension must fail closed with its exact typed refusal code.
    let valid = status_request(&fixture, &open_op, conversation, 10);
    let negatives = [
        (
            "stale_mutation_floor_fence",
            "prepared_agent_stale_fence",
            PreparedAgentStatusRequest {
                authority_fence: 4,
                ..valid.clone()
            },
        ),
        (
            "stale_live_claim_fence_above_mutation_floor",
            "prepared_agent_stale_fence",
            PreparedAgentStatusRequest {
                authority_fence: 6,
                ..valid.clone()
            },
        ),
        (
            "wrong_boot",
            "prepared_agent_identity_invalid",
            PreparedAgentStatusRequest {
                boot_id: "f".repeat(32),
                ..valid.clone()
            },
        ),
        (
            "wrong_sandbox",
            "prepared_agent_identity_invalid",
            PreparedAgentStatusRequest {
                sandbox_id: "foreign-sandbox".into(),
                ..valid.clone()
            },
        ),
        (
            "wrong_generation",
            "prepared_agent_identity_invalid",
            PreparedAgentStatusRequest {
                generation: 2,
                ..valid.clone()
            },
        ),
        (
            "wrong_home_identity",
            "prepared_agent_identity_invalid",
            PreparedAgentStatusRequest {
                home_identity: "b".repeat(43),
                ..valid.clone()
            },
        ),
        (
            "wrong_workspace",
            "prepared_agent_unavailable",
            PreparedAgentStatusRequest {
                workspace_id: "workspace-other".into(),
                ..valid.clone()
            },
        ),
        (
            "wrong_slot",
            "prepared_agent_unavailable",
            PreparedAgentStatusRequest {
                slot: AgentSlot::new("agent-other"),
                ..valid.clone()
            },
        ),
        (
            "wrong_open_op",
            "prepared_agent_unavailable",
            PreparedAgentStatusRequest {
                open_rt_op_id: id(999),
                ..valid.clone()
            },
        ),
        (
            "wrong_conversation",
            "prepared_agent_slot_invalid",
            PreparedAgentStatusRequest {
                conversation_id: ConversationId::new("another-conversation"),
                ..valid.clone()
            },
        ),
    ];
    for (label, expected_code, bad) in negatives {
        assert_rejected(
            post_prepared_status(&cross_am_client, &fixture, &bad).await,
            expected_code,
            label,
        );
    }

    // Ending the live Agent process immediately invalidates the prepared status check.
    let bridge = supervisor.bridge(SLOT).await.unwrap();
    bridge.seal_slot_ingress().await;
    bridge.wait_reaped().await.unwrap();
    assert_rejected(
        post_prepared_status(&cross_am_client, &fixture, &valid).await,
        "prepared_agent_not_live",
        "ended_process",
    );
}

#[tokio::test]
async fn prepared_agent_status_preserves_existing_owner_checks_on_conversation_attachment() {
    let fixture = Fixture::new().await;
    let open_op = id(303);
    let opened = prepare_unowned_slot(&fixture, &open_op, 4).await;
    let cross_am_client = reqwest::Client::new();

    // Unowned cold cross-AM prepared status succeeds with no owner header or receipt cache.
    let req = status_request(&fixture, &open_op, &opened.receipt.conversation_id, 5);
    let ResponseFrame::PreparedAgentStatus(reply) =
        post_prepared_status(&cross_am_client, &fixture, &req).await
    else {
        panic!("expected prepared agent status before ordinary attachment");
    };
    reply.validate_for(&req).unwrap();

    // Ordinary conversation WebSocket attachment still enforces exact owner & receipt binding.
    assert_receipt_bound_attachment(&fixture, &opened.receipt).await;
}

#[tokio::test]
async fn prepared_agent_status_rejects_credentialed_and_restarted_runtimes() {
    let (mut fixture, supervisor) = Fixture::new_with_supervisor().await;
    let open_op = id(203);
    let opened = prepare_unowned_slot(&fixture, &open_op, 4).await;
    let conversation = opened.receipt.conversation_id.clone();
    let old_boot = fixture.runtime.boot_id.clone();
    let client = reqwest::Client::new();

    // Alive and unowned -> passes.
    let req = status_request(&fixture, &open_op, &conversation, 4);
    assert!(matches!(
        post_prepared_status(&client, &fixture, &req).await,
        ResponseFrame::PreparedAgentStatus(_)
    ));

    // Once owned (credential installed -> Phase::Credentialed), prepared check rejects.
    let rotation = json!({
        "t": "rotate_credential",
        "d": fixture.envelope(5, 5, false, json!({
            "rt_op_id": id(204),
            "credential": credential(),
        })),
    });
    let rotated: ControlResponse = fixture.receipt("/runtime/control", &rotation, None).await;
    assert!(matches!(rotated, ControlResponse::RotateCredential(_)));
    assert_rejected(
        post_prepared_status(
            &client,
            &fixture,
            &status_request(&fixture, &open_op, &conversation, 6),
        )
        .await,
        "prepared_agent_not_unowned",
        "credentialed_runtime",
    );

    // After supervisor restart (new boot_id, live prepared process gone), both old and new boot fail.
    let bridge = supervisor.bridge(SLOT).await.unwrap();
    bridge.seal_slot_ingress().await;
    bridge.wait_reaped().await.unwrap();
    drop(supervisor);
    fixture.restart().await;
    assert_ne!(fixture.runtime.boot_id, old_boot);

    let mut old_boot_req = status_request(&fixture, &open_op, &conversation, 7);
    old_boot_req.boot_id = old_boot;
    assert_rejected(
        post_prepared_status(&client, &fixture, &old_boot_req).await,
        "prepared_agent_identity_invalid",
        "restarted_old_boot",
    );
    let new_boot_req = status_request(&fixture, &open_op, &conversation, 7);
    assert_rejected(
        post_prepared_status(&client, &fixture, &new_boot_req).await,
        "prepared_agent_unavailable",
        "restarted_new_boot",
    );
}
