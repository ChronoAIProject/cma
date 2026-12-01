//! Retained OpenSandbox lifecycle operations use only the runtime control route.
use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use crate::wire::v4::{
    CredentialPlan, RestoreAndReopenBatchPayload, RestoreAndReopenBatchReceipt,
    RestoreAndReopenBatchRequest,
};

fn request() -> RestoreAndReopenBatchRequest {
    let (open, _) = super::super::open::open_fixture();
    let mut provenance = open.provenance.unwrap();
    provenance.workspace_id = None;
    FencedRequest::new_v4(
        7,
        RestoreAndReopenBatchPayload {
            rt_op_id: "b".repeat(64),
            credential: CredentialPlan {
                value: crate::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            pending_dir_tombstones: Vec::new(),
            agents: Vec::new(),
        },
        provenance,
    )
}

#[tokio::test]
async fn retained_opensandbox_rejects_another_runtime_lineage_before_provider_io() {
    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "fixture",
    ))
    .unwrap();
    let handle = RuntimeHandle::new("runtime-one");
    transport
        .bind_runtime(&handle, "another-sandbox")
        .await
        .unwrap();

    let result = transport
        .exchange_mutation(&handle, &HostedMutation::RestoreAndReopen(request()))
        .await;
    assert!(matches!(result, Err(AdapterError::Rejected(_))));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), provider.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn retained_opensandbox_reopens_without_archive_authority() {
    let runtime = listener().await;
    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "fixture",
    ))
    .unwrap();
    let provider_task = spawn_http(
        provider,
        json_response(&serde_json::json!({
            "endpoint": format!("{}/proxy/3001", runtime.local_addr().unwrap()),
        })),
    );
    let request = request();
    let receipt = FencedReceipt::new(
        request.authority_fence,
        RestoreAndReopenBatchReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            agents: Vec::new(),
        },
    );
    let runtime_task = spawn_http(runtime, json_response(&receipt));
    let handle = RuntimeHandle::new("runtime-one");
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    assert_eq!(
        transport
            .exchange_mutation(&handle, &HostedMutation::RestoreAndReopen(request.clone()))
            .await
            .unwrap(),
        HostedMutationReceipt::RestoreAndReopen(receipt)
    );

    provider_task.await.unwrap();
    let bytes = runtime_task.await.unwrap();
    let text = request_text(bytes);
    let (headers, body) = text.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /proxy/3001/runtime/restore-reopen-batch HTTP/1.1"));
    assert!(headers
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: fixture"));
    assert_eq!(
        serde_json::from_str::<RestoreAndReopenBatchRequest>(body).unwrap(),
        request
    );
}

#[tokio::test]
async fn purge_and_retirement_remove_only_superseded_attachment_receipts() {
    use crate::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotReceipt};

    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        "http://localhost",
        "fixture",
    ))
    .unwrap();
    let handle = RuntimeHandle::new("runtime-1");
    let (request, response) = super::super::open::open_fixture();
    let provenance = request.provenance.clone().unwrap();
    let slot = response.receipt.resources.agent_id.clone();
    let conversation = response.receipt.conversation_id.clone();
    let key = (handle.clone(), slot.clone());
    let open_id = request.request.rt_op_id.clone();
    let open = HostedMutation::OpenComplete(request.clone());
    let open_receipt = HostedMutationReceipt::OpenComplete(response.clone());
    let mut advanced_receipt = response.clone();
    advanced_receipt.authority_fence = 8;
    let advanced_receipt = HostedMutationReceipt::OpenComplete(advanced_receipt);
    let initial = transport
        .attachment_mutation(&handle, &open, &provenance, &open_id)
        .await;
    let delayed = transport
        .attachment_mutation(&handle, &open, &provenance, &open_id)
        .await;
    transport
        .remember_attachment_receipts(&handle, &provenance, initial, &advanced_receipt, None)
        .await
        .unwrap();

    let older_ack = transport
        .attachment_mutation(&handle, &open, &provenance, &open_id)
        .await;
    transport
        .remember_attachment_receipts(&handle, &provenance, older_ack, &open_receipt, None)
        .await
        .unwrap();
    let (identity, _) = transport
        .attachment_identity(&key, 8, conversation.0.as_ref())
        .await
        .unwrap();
    let mut old_identity = identity.unwrap();
    assert_eq!(old_identity.authority_fence, 8);

    let purge_id = "e".repeat(64);
    let purge = |fence, provenance| {
        HostedMutation::PurgeSlot(FencedRequest::new_v4(
            fence,
            PurgeAgentSlotPayload {
                rt_op_id: purge_id.clone(),
                slot: slot.clone(),
                worktree: None,
            },
            provenance,
        ))
    };
    let purged = |fence| {
        HostedMutationReceipt::PurgeSlot(FencedReceipt::new(
            fence,
            PurgeAgentSlotReceipt {
                rt_op_id: purge_id.clone(),
                slot: slot.clone(),
            },
        ))
    };
    let mut old_purge = provenance.clone();
    old_purge.originating_fence -= 1;
    let stamp = transport
        .attachment_mutation(&handle, &purge(7, old_purge.clone()), &old_purge, &purge_id)
        .await;
    transport
        .remember_attachment_receipts(&handle, &old_purge, stamp, &purged(7), None)
        .await
        .unwrap();
    assert!(transport
        .state
        .lock()
        .await
        .attachment_receipts
        .contains_key(&key));

    let stamp = transport
        .attachment_mutation(
            &handle,
            &purge(8, provenance.clone()),
            &provenance,
            &purge_id,
        )
        .await;
    transport
        .remember_attachment_receipts(&handle, &provenance, stamp, &purged(8), None)
        .await
        .unwrap();
    transport
        .remember_attachment_receipts(&handle, &provenance, delayed, &open_receipt, None)
        .await
        .unwrap();
    assert!(!transport
        .state
        .lock()
        .await
        .attachment_receipts
        .contains_key(&key));

    let mut replacement = request;
    replacement.request.rt_op_id = "f".repeat(64);
    let replacement_id = replacement.request.rt_op_id.clone();
    let mut replacement_receipt = response;
    replacement_receipt.authority_fence = 8;
    replacement_receipt.receipt.rt_op_id = replacement_id.clone();
    let stamp = transport
        .attachment_mutation(
            &handle,
            &HostedMutation::OpenComplete(replacement),
            &provenance,
            &replacement_id,
        )
        .await;
    transport
        .remember_attachment_receipts(
            &handle,
            &provenance,
            stamp,
            &HostedMutationReceipt::OpenComplete(replacement_receipt),
            None,
        )
        .await
        .unwrap();
    let delayed = transport
        .attachment_mutation(&handle, &open, &provenance, &open_id)
        .await;
    transport
        .remember_attachment_receipts(&handle, &provenance, delayed, &open_receipt, None)
        .await
        .unwrap();
    let (identity, _) = transport
        .attachment_identity(&key, 8, conversation.0.as_ref())
        .await
        .unwrap();
    assert_eq!(identity.unwrap().rt_op_id, replacement_id);

    let (mut later, mut later_reply) = super::super::open::open_fixture();
    let mut later_provenance = provenance.clone();
    later_provenance.originating_fence = 9;
    later.authority_fence = 9;
    later.provenance = Some(later_provenance.clone());
    later.request.rt_op_id = "b".repeat(64);
    let later_id = later.request.rt_op_id.clone();
    later_reply.authority_fence = 9;
    later_reply.receipt.rt_op_id = later_id.clone();
    let stamp = transport
        .attachment_mutation(
            &handle,
            &HostedMutation::OpenComplete(later),
            &later_provenance,
            &later_id,
        )
        .await;
    transport
        .remember_attachment_receipts(
            &handle,
            &later_provenance,
            stamp,
            &HostedMutationReceipt::OpenComplete(later_reply),
            None,
        )
        .await
        .unwrap();
    old_identity.authority_fence = 10;
    let stale = crate::hosted::with_hosted_attachment_identity(
        old_identity,
        transport.attachment_identity(&key, 10, conversation.0.as_ref()),
    )
    .await;
    assert!(matches!(stale, Err(AdapterError::Rejected(_))));

    let outstanding = transport
        .attachment_mutation(&handle, &open, &provenance, &open_id)
        .await;
    transport.retire(&handle).await.unwrap();
    transport
        .remember_attachment_receipts(&handle, &provenance, outstanding, &open_receipt, None)
        .await
        .unwrap();
    let state = transport.state.lock().await;
    assert!(state.attachment_receipts.is_empty());
    assert!(state.attachment_order.is_empty());
}

#[tokio::test]
async fn delayed_batch_reopen_records_only_current_slots() {
    use crate::wire::v4::{
        AgentReopenOutcome, PurgeAgentSlotPayload, PurgeAgentSlotReceipt, ReopenAgent, Reopened,
    };

    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        "http://localhost",
        "fixture",
    ))
    .unwrap();
    let handle = RuntimeHandle::new("runtime-1");
    let (open, opened) = super::super::open::open_fixture();
    let first_slot = open.request.resources.agent_id.clone();
    let second_slot = AgentSlot::new("agent-2");
    let mut batch = request();
    for slot in [&first_slot, &second_slot] {
        batch.request.agents.push(ReopenAgent {
            agent_id: slot.clone(),
            conversation_id: opened.receipt.conversation_id.clone(),
            cwd: opened.receipt.resources.worktree_path.clone(),
            home: opened.receipt.resources.home.clone(),
            launch: open.request.launch.clone(),
        });
    }
    let batch_id = batch.request.rt_op_id.clone();
    let batch_provenance = batch.provenance.clone().unwrap();
    let batch_receipt = HostedMutationReceipt::RestoreAndReopen(FencedReceipt::new(
        7,
        RestoreAndReopenBatchReceipt {
            rt_op_id: batch_id.clone(),
            agents: batch
                .request
                .agents
                .iter()
                .map(|agent| {
                    AgentReopenOutcome::Reopened(Reopened {
                        agent_id: agent.agent_id.clone(),
                        conversation_id: agent.conversation_id.clone(),
                    })
                })
                .collect(),
        },
    ));
    let delayed = transport
        .attachment_mutation(
            &handle,
            &HostedMutation::RestoreAndReopen(batch),
            &batch_provenance,
            &batch_id,
        )
        .await;
    let provenance = open.provenance.unwrap();
    let purge_id = "c".repeat(64);
    let purge = HostedMutation::PurgeSlot(FencedRequest::new_v4(
        7,
        PurgeAgentSlotPayload {
            rt_op_id: purge_id.clone(),
            slot: first_slot.clone(),
            worktree: None,
        },
        provenance.clone(),
    ));
    let purge_receipt = HostedMutationReceipt::PurgeSlot(FencedReceipt::new(
        7,
        PurgeAgentSlotReceipt {
            rt_op_id: purge_id.clone(),
            slot: first_slot.clone(),
        },
    ));
    let stamp = transport
        .attachment_mutation(&handle, &purge, &provenance, &purge_id)
        .await;
    transport
        .remember_attachment_receipts(&handle, &provenance, stamp, &purge_receipt, None)
        .await
        .unwrap();
    transport
        .remember_attachment_receipts(&handle, &batch_provenance, delayed, &batch_receipt, None)
        .await
        .unwrap();
    let state = transport.state.lock().await;
    assert!(!state
        .attachment_receipts
        .contains_key(&(handle.clone(), first_slot)));
    assert_eq!(
        state.attachment_receipts[&(handle, second_slot)]
            .identity
            .rt_op_id,
        batch_id
    );
}

#[tokio::test]
async fn conflicting_batch_reopen_leaves_every_attachment_unchanged() {
    use crate::wire::v4::{AgentReopenOutcome, ReopenAgent, Reopened};

    for conflict_first in [false, true] {
        let transport = ProviderHostedControlTransport::for_retained_opensandbox(
            SandboxClient::new("http://localhost", "fixture"),
        )
        .unwrap();
        let handle = RuntimeHandle::new("runtime-1");
        let (open, opened) = super::super::open::open_fixture();
        let current_slot = open.request.resources.agent_id.clone();
        let other_slot = AgentSlot::new("agent-2");
        let conversation = opened.receipt.conversation_id.clone();
        let agent = |slot: AgentSlot, conversation_id| ReopenAgent {
            agent_id: slot,
            conversation_id,
            cwd: opened.receipt.resources.worktree_path.clone(),
            home: opened.receipt.resources.home.clone(),
            launch: open.request.launch.clone(),
        };
        let mut batch = request();
        batch.request.agents = vec![agent(current_slot.clone(), conversation.clone())];
        let operation = batch.request.rt_op_id.clone();
        let provenance = batch.provenance.clone().unwrap();
        let receipt = |batch: &RestoreAndReopenBatchRequest| {
            HostedMutationReceipt::RestoreAndReopen(FencedReceipt::new(
                batch.authority_fence,
                RestoreAndReopenBatchReceipt {
                    rt_op_id: operation.clone(),
                    agents: batch
                        .request
                        .agents
                        .iter()
                        .map(|agent| {
                            AgentReopenOutcome::Reopened(Reopened {
                                agent_id: agent.agent_id.clone(),
                                conversation_id: agent.conversation_id.clone(),
                            })
                        })
                        .collect(),
                },
            ))
        };
        let initial = transport
            .attachment_mutation(
                &handle,
                &HostedMutation::RestoreAndReopen(batch.clone()),
                &provenance,
                &operation,
            )
            .await;
        transport
            .remember_attachment_receipts(&handle, &provenance, initial, &receipt(&batch), None)
            .await
            .unwrap();
        batch.authority_fence += 1;
        batch.request.agents[0].conversation_id =
            crate::ConversationId::new("contradictory-conversation");
        batch
            .request
            .agents
            .push(agent(other_slot.clone(), conversation.clone()));
        if !conflict_first {
            batch.request.agents.swap(0, 1);
        }
        let conflicting = transport
            .attachment_mutation(
                &handle,
                &HostedMutation::RestoreAndReopen(batch.clone()),
                &provenance,
                &operation,
            )
            .await;
        assert!(matches!(
            transport
                .remember_attachment_receipts(
                    &handle,
                    &provenance,
                    conflicting,
                    &receipt(&batch),
                    None
                )
                .await,
            Err(AdapterError::Rejected(_))
        ));
        let state = transport.state.lock().await;
        let original = &state.attachment_receipts[&(handle.clone(), current_slot)].identity;
        assert_eq!(original.conversation_id, conversation);
        assert_eq!(original.authority_fence, 7);
        assert!(!state
            .attachment_receipts
            .contains_key(&(handle.clone(), other_slot.clone())));
        assert!(state.attachment_order[&(handle, other_slot)]
            .accepted
            .is_none());
    }
}
