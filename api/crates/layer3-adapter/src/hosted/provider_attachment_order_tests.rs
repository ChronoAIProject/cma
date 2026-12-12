//! Exercise the provider's original reservations, typed replies and fenced lookup on one boot.
use super::super::discovery::AttachmentMutation;
use super::*;
use crate::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use crate::wire::v4::*;

struct Fixture {
    transport: ProviderHostedControlTransport,
    handle: RuntimeHandle,
    agent: ReopenAgent,
    proof: MutationProvenance,
}

type Exchange = (HostedMutation, HostedMutationReceipt);

impl Fixture {
    fn new() -> Self {
        let (open, opened) = super::super::open::open_fixture();
        let resources = opened.receipt.resources;
        let mut proof = open.provenance.unwrap();
        proof.runtime.home_identity = "a".repeat(43);
        Self {
            transport: ProviderHostedControlTransport::for_retained_opensandbox(
                SandboxClient::new("http://localhost", "fixture"),
            )
            .unwrap(),
            handle: RuntimeHandle::new("runtime-one"),
            agent: ReopenAgent {
                agent_id: resources.agent_id,
                conversation_id: opened.receipt.conversation_id,
                cwd: resources.worktree_path,
                home: resources.home,
                launch: open.request.launch,
            },
            proof,
        }
    }

    fn reopened(&self) -> Reopened {
        Reopened {
            agent_id: self.agent.agent_id.clone(),
            conversation_id: self.agent.conversation_id.clone(),
        }
    }

    fn restore(&self, origin: u64, authority: u64, id: &str, fault: bool) -> Exchange {
        let mut batch = super::retirement::retained_reopen_request();
        batch.authority_fence = authority;
        batch.provenance.as_mut().unwrap().originating_fence = origin;
        batch.request.rt_op_id = id.into();
        batch.request.agents.push(self.agent.clone());
        let outcome = if fault {
            AgentReopenOutcome::AgentFault(AgentFault {
                agent_id: self.agent.agent_id.clone(),
                code: "agent_fault".into(),
                detail: "test".into(),
            })
        } else {
            AgentReopenOutcome::Reopened(self.reopened())
        };
        (
            HostedMutation::RestoreAndReopen(batch),
            HostedMutationReceipt::RestoreAndReopen(FencedReceipt::new(
                authority,
                RestoreAndReopenBatchReceipt {
                    rt_op_id: id.into(),
                    agents: vec![outcome],
                },
            )),
        )
    }

    fn restart(&self, origin: u64, authority: u64, id: &str) -> Exchange {
        let mut proof = self.proof.clone();
        proof.originating_fence = origin;
        (
            HostedMutation::Restart(FencedRequest::new_v4(
                authority,
                RestartAgentPayload {
                    rt_op_id: id.into(),
                    agent: self.agent.clone(),
                },
                proof,
            )),
            HostedMutationReceipt::Restart(FencedReceipt::new(
                authority,
                RestartAgentReceipt {
                    rt_op_id: id.into(),
                    reopened: self.reopened(),
                },
            )),
        )
    }

    fn purge(&self, origin: u64, authority: u64, id: &str) -> Exchange {
        let mut proof = self.proof.clone();
        proof.originating_fence = origin;
        let slot = self.agent.agent_id.clone();
        (
            HostedMutation::PurgeSlot(FencedRequest::new_v4(
                authority,
                PurgeAgentSlotPayload {
                    rt_op_id: id.into(),
                    slot: slot.clone(),
                    worktree: None,
                },
                proof,
            )),
            HostedMutationReceipt::PurgeSlot(FencedReceipt::new(
                authority,
                PurgeAgentSlotReceipt {
                    rt_op_id: id.into(),
                    slot,
                },
            )),
        )
    }

    async fn issue(&self, exchange: &Exchange) -> AttachmentMutation {
        let (_, id, proof) = exchange.0.authority();
        self.transport
            .attachment_mutation(&self.handle, &exchange.0, proof.unwrap(), id)
            .await
            .unwrap()
    }

    async fn reply(&self, stamp: AttachmentMutation, exchange: &Exchange) {
        self.transport
            .remember_attachment_receipts(
                &self.handle,
                exchange.0.authority().2.unwrap(),
                stamp,
                &exchange.1,
            )
            .await
            .unwrap();
    }

    async fn submit(&self, exchange: &Exchange) {
        self.reply(self.issue(exchange).await, exchange).await;
    }

    async fn select(&self, exchange: &Exchange) -> crate::Result<Option<HostedAttachmentIdentity>> {
        let (authority, operation, proof) = exchange.0.authority();
        let identity = HostedAttachmentIdentity {
            runtime: self.handle.clone(),
            slot: self.agent.agent_id.clone(),
            authority_fence: authority,
            boot_id: proof.unwrap().runtime.boot_id.clone(),
            rt_op_id: operation.into(),
            conversation_id: self.agent.conversation_id.clone(),
            stream_id: None,
        };
        let key = (self.handle.clone(), self.agent.agent_id.clone());
        with_hosted_attachment_identity(
            identity,
            self.transport.attachment_identity(
                &key,
                authority,
                self.agent.conversation_id.0.as_ref(),
            ),
        )
        .await
        .map(|(id, _)| id)
    }
}

async fn restore_then_restart(restore_fence: u64) {
    let fixture = Fixture::new();
    let batch_id = "b".repeat(64);
    let batch = fixture.restore(restore_fence, restore_fence, &batch_id, false);
    let restart = fixture.restart(5, 5, &"d".repeat(64));
    fixture.submit(&batch).await;
    fixture.submit(&restart).await;
    assert!(
        matches!(fixture.select(&restart).await, Ok(Some(_))),
        "acknowledged Agent Restart must replace the Sandbox restore attachment"
    );
    let renewed = fixture.restore(restore_fence, 11, &batch_id, false);
    fixture.submit(&renewed).await;
    assert!(
        fixture.select(&batch).await.is_err(),
        "renewed Restore cannot resurrect its attachment"
    );
    let selected = fixture.select(&restart).await.unwrap().unwrap();
    assert_eq!(selected.rt_op_id, restart.0.authority().1);
    assert_eq!(selected.authority_fence, 5);
}

#[tokio::test]
async fn restore_seven_then_agent_restart_five_selects_the_restart_receipt() {
    restore_then_restart(7).await;
}

#[tokio::test]
async fn restore_five_then_agent_restart_five_selects_the_restart_receipt() {
    restore_then_restart(5).await;
}

#[tokio::test]
async fn late_restore_success_and_fault_preserve_the_newer_restart() {
    for fault in [false, true] {
        let fixture = Fixture::new();
        let batch = fixture.restore(7, 7, &"b".repeat(64), fault);
        let pending = fixture.issue(&batch).await;
        let restart = fixture.restart(5, 5, &"d".repeat(64));
        fixture.submit(&restart).await;
        fixture.reply(pending, &batch).await;
        fixture.submit(&batch).await;
        assert!(
            fixture.select(&restart).await.is_ok(),
            "delayed Sandbox outcome must preserve the later issued Agent Restart"
        );
        fixture
            .submit(&fixture.restore(6, 15, &"a".repeat(64), false))
            .await;
        assert!(
            fixture.select(&restart).await.is_ok(),
            "late Restore still bounds older Sandbox origins"
        );
    }
}

#[tokio::test]
async fn purge_after_restore_tombstones_the_slot_until_a_fresh_restart() {
    let fixture = Fixture::new();
    let batch = fixture.restore(7, 7, &"b".repeat(64), false);
    fixture.submit(&batch).await;
    let purge_id = "c".repeat(64);
    let purge = fixture.purge(5, 5, &purge_id);
    fixture.submit(&purge).await;
    assert!(
        fixture.select(&batch).await.is_err(),
        "Agent Purge 5 must invalidate Sandbox Restore 7"
    );
    fixture.submit(&batch).await;
    assert!(
        fixture.select(&batch).await.is_err(),
        "old Restore must not undo a purge"
    );
    let next = fixture.restart(6, 6, &"d".repeat(64));
    fixture.submit(&next).await;
    fixture.submit(&fixture.purge(5, 19, &purge_id)).await;
    assert!(
        fixture.select(&next).await.is_ok(),
        "renewed historical purge cannot remove its successor"
    );
}

#[tokio::test]
async fn fresh_restore_fault_holds_tombstone_against_a_late_restart() {
    let fixture = Fixture::new();
    let restart = fixture.restart(9, 9, &"a".repeat(64));
    let pending = fixture.issue(&restart).await;
    fixture.submit(&restart).await;
    let fault = fixture.restore(5, 5, &"b".repeat(64), true);
    fixture.submit(&fault).await;
    assert!(
        fixture.select(&restart).await.is_err(),
        "Sandbox fault 5 must invalidate Agent Restart 9"
    );
    fixture.reply(pending, &restart).await;
    assert!(
        fixture.select(&restart).await.is_err(),
        "late Restart cannot undo the batch fault"
    );
    let successor = fixture.restart(10, 10, &"c".repeat(64));
    fixture.submit(&successor).await;
    fixture.submit(&fault).await;
    assert!(fixture.select(&successor).await.is_ok());
}

#[tokio::test]
async fn same_domain_origin_and_authority_survive_a_sandbox_handoff() {
    let fixture = Fixture::new();
    let restart = fixture.restart(7, 9, &"a".repeat(64));
    fixture.submit(&restart).await;
    let batch = fixture.restore(15, 15, &"b".repeat(64), false);
    fixture.submit(&batch).await;
    fixture
        .submit(&fixture.restart(6, 20, &"c".repeat(64)))
        .await;
    fixture
        .submit(&fixture.restart(8, 8, &"d".repeat(64)))
        .await;
    assert!(
        fixture.select(&batch).await.is_ok(),
        "stale Agent origins and lower Agent authority stay fenced across Restore"
    );
    let next = fixture.restart(8, 10, &"d".repeat(64));
    fixture.submit(&next).await;
    fixture
        .submit(&fixture.restart(7, 20, &"a".repeat(64)))
        .await;
    assert!(
        fixture.select(&next).await.is_ok(),
        "valid Agent successor must survive stale same-domain replay"
    );
}

#[tokio::test]
async fn purge_closes_the_restored_link_and_a_delayed_purge_keeps_its_replacement() {
    let f = Fixture::new();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let register = async |domain, fence| {
        let epochs = f.transport.open_epochs(&key).await;
        let (updates, receive) = tokio::sync::mpsc::channel(4);
        let (opened, socket) =
            crate::hosted::acp::tests::open_idle_fixture(key.1.as_str(), updates).await;
        let authority = LinkAuthority {
            fence,
            receipt_domain: Some(domain),
        };
        let channel = f
            .transport
            .register_link_with_fence(key.clone(), epochs, opened, None, Some(authority))
            .await
            .unwrap();
        (channel, socket, receive)
    };
    f.submit(&f.restore(7, 7, &"b".repeat(64), false)).await;
    let original = register(AttachmentDomain::Sandbox, 7).await;
    let purge_id = "c".repeat(64);
    let purge = f.purge(5, 5, &purge_id);
    let pending = f.issue(&purge).await;
    f.submit(&purge).await;
    assert!(!f.transport.state.lock().await.links.contains_key(&key),
        "accepted Agent Purge must close the exact restored link despite the independent Sandbox fence");
    f.submit(&f.restart(6, 6, &"d".repeat(64))).await;
    let replacement = register(AttachmentDomain::Agent, 6).await;
    let id = f.transport.state.lock().await.links[&key].id;
    f.reply(pending, &purge).await;
    f.submit(&f.purge(5, 21, &purge_id)).await;
    assert_eq!(
        f.transport.state.lock().await.links[&key].id,
        id,
        "a delayed or renewed purge must preserve the replacement socket"
    );
    f.transport.retire(&key.0).await.unwrap();
    drop((original, replacement));
}

#[tokio::test]
async fn cross_domain_eviction_preserves_pending_operations_and_the_replay_horizon() {
    use super::super::binding::ATTACHMENT_OPERATION_HISTORY;
    let f = Fixture::new();
    let restore = f.restore(7, 7, &"a".repeat(64), false);
    let mut pending = Vec::new();
    for n in 0..ATTACHMENT_OPERATION_HISTORY {
        pending.push(f.issue(&f.restart(9, 9, &format!("{n:064x}"))).await);
    }
    let reserve_restore = || {
        let (_, id, proof) = restore.0.authority();
        f.transport
            .attachment_mutation(&f.handle, &restore.0, proof.unwrap(), id)
    };
    assert!(
        reserve_restore().await.is_err(),
        "in-flight requests must keep their original stamps"
    );
    drop(pending);
    f.submit(&restore).await;
    let old = f.restart(9, 20, &format!("{:064x}", 0));
    let (_, id, proof) = old.0.authority();
    assert!(
        f.transport
            .attachment_mutation(&f.handle, &old.0, proof.unwrap(), id)
            .await
            .is_err(),
        "evicted Agent operation cannot return with a fresh sequence"
    );
    let next = f.restart(10, 10, &"c".repeat(64));
    f.submit(&next).await;
    f.submit(&restore).await;
    assert!(f.select(&next).await.is_ok());
}

#[tokio::test]
async fn previously_unseen_historical_restart_must_not_replace_current_restore() {
    let first = Fixture::new();
    let restart = first.restart(5, 5, &"d".repeat(64));
    first.submit(&restart).await;
    let second = Fixture::new();
    let batch = second.restore(7, 7, &"b".repeat(64), false);
    second.submit(&batch).await;
    // The ledger returns the same inner receipt. This AM never issued the original Restart.
    second.submit(&restart).await;
    assert!(
        second.select(&batch).await.is_ok(),
        "a first-seen retained acknowledgement must not displace the live Restore"
    );
}

#[tokio::test]
async fn unseen_historical_purge_must_leave_the_newer_restored_link_open() {
    let first = Fixture::new();
    let purge = first.purge(5, 5, &"c".repeat(64));
    first.submit(&purge).await;
    let second = Fixture::new();
    let batch = second.restore(7, 7, &"b".repeat(64), false);
    second.submit(&batch).await;
    let key = (second.handle.clone(), second.agent.agent_id.clone());
    let epochs = second.transport.open_epochs(&key).await;
    let (updates, _receive) = tokio::sync::mpsc::channel(4);
    let (bridge, _socket) =
        crate::hosted::acp::tests::open_idle_fixture(key.1.as_str(), updates).await;
    let authority = LinkAuthority {
        fence: 7,
        receipt_domain: Some(AttachmentDomain::Sandbox),
    };
    let _channel = second
        .transport
        .register_link_with_fence(key.clone(), epochs, bridge, None, Some(authority))
        .await
        .unwrap();
    let original = second.transport.state.lock().await.links[&key].id;
    second.submit(&purge).await;
    assert_eq!(
        second
            .transport
            .state
            .lock()
            .await
            .links
            .get(&key)
            .map(|link| link.id),
        Some(original),
        "first-seen historical Purge must leave the later Restore socket registered"
    );
}
