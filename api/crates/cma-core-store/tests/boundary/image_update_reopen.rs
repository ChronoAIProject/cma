use super::image_update_batch::batch;
use super::image_update_terminal::unrecorded;
use super::operation_phase::Unanswered;
use super::retained_revive_readback::unreachable_session;
use super::revive_publication::{answer, authority, binding, reopened, unread, AT};
use super::sandbox_operation_completion::{fenced, update};
use cma_core_store::retained_revive_agents::RetainedAgentPublication;
use cma_core_store::sandbox_transactions::image_update_reopen::{
    attachment_fields, published_update, reopened_agent, require_kept_credential,
    ImageUpdatePublication, ImageUpdateReopenChanges, ImageUpdateReopenCompanions,
};
use cma_core_store::sandbox_transactions::image_update_reopen_rules::first_update_agent;
use cma_core_store::sandbox_transactions::revive_publication::{
    CredentialCustody, RevivePublicationCalls,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::{OperationContext, RollbackCause};
use cma_sandbox_domain::OpExecPhase::{Executing, FencingRollback};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, SandboxCredentialSource};
use layer2_core::{AgentId, SandboxId, SubjectId};
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::{AgentSlot, ConversationId, RuntimeHandle};
use mongodb::bson::{doc, Bson, Document};
use std::collections::BTreeMap;

fn conflicts<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

/// A paused Agent that this update holds, and the answer that reopens it.
struct Reopen {
    ctx: OperationContext,
    rows: Vec<Document>,
    held: Agent,
    lease: ActiveOpLease,
    answer: HostedAttachmentIdentity,
    changes: ImageUpdateReopenChanges,
}

fn attach(change: impl FnOnce(&mut Reopen)) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let ctx = update(Executing);
    let (held, next) = reopened(AgentStatus::Ready);
    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.runtime = Some(binding(3, "started"));
    let mut answer = answer();
    answer.authority_fence = ctx.lease.op_fence;
    let mut lease = ctx.lease.clone();
    lease.op_fence += 1;
    let mut reopen = Reopen {
        ctx,
        rows: vec![doc! {}],
        held,
        lease,
        answer,
        changes: ImageUpdateReopenChanges {
            next: sandbox,
            agents: vec![next],
            attachments: BTreeMap::new(),
            tombstones: vec![],
        },
    };
    change(&mut reopen);
    reopen.held.hydrate_operation_lease(Some(reopen.lease));
    let attachments = &mut reopen.changes.attachments;
    attachments.insert(reopen.held.id.clone(), reopen.answer);
    attachment_fields(&reopen.ctx, &reopen.rows, &[reopen.held], &reopen.changes)
}

#[test]
fn the_first_exact_agent_wins() {
    assert_eq!(first_update_agent(&["ab", "a", "a"], "a"), Some(1));
    assert_eq!(first_update_agent(&["a", "ab"], "a"), Some(0));
    assert_eq!(first_update_agent(&["ab", "A"], "a"), None);
    assert_eq!(first_update_agent(&[], "a"), None);
    let attached = attach(|reopen| {
        let mut duplicate = reopen.changes.agents[0].clone();
        duplicate.agent.status = AgentStatus::Failed;
        reopen.changes.agents.push(duplicate);
    });
    assert!(attached.is_ok());
    assert!(conflicts(attach(|reopen| reopen.rows.clear())));
    assert!(conflicts(attach(|reopen| reopen.changes.agents.clear())));
}

#[test]
fn a_reopened_agent_needs_the_proof_of_its_update() {
    let attached = attach(|_| ()).ok().unwrap();
    let fence = i64::try_from(update(Executing).lease.op_fence).unwrap();
    assert_eq!(
        attached.values().collect::<Vec<_>>(),
        [&doc! {
            "version": 1_i64,
            "runtime_id": "runtime",
            "provision_generation": 3_i64,
            "boot_id": "started",
            "rt_op_id": "attach",
            "authority_fence": fence,
            "conversation_id": "conversation",
            "conversation_generation": 5_i64,
            "stream_id": Bson::Null,
        }]
    );
    let changes: [fn(&mut Reopen); 22] = [
        |reopen| reopen.lease.op_kind = MajorOpKind::PauseSandbox,
        |reopen| reopen.lease.op_id = "another".into(),
        |reopen| reopen.answer.authority_fence += 1,
        |reopen| reopen.answer.authority_fence -= 1,
        |reopen| reopen.answer.slot = AgentSlot("another".into()),
        |reopen| reopen.answer.runtime = RuntimeHandle::new("another"),
        |reopen| reopen.answer.boot_id = "stopped".into(),
        |reopen| reopen.answer.rt_op_id.clear(),
        |reopen| reopen.answer.conversation_id = ConversationId::new("another"),
        |reopen| reopen.changes.agents[0].agent.status = AgentStatus::Failed,
        |reopen| reopen.changes.agents[0].agent.owner = SubjectId("another".into()),
        |reopen| reopen.changes.agents[0].agent.sandbox_id = SandboxId("another".into()),
        |reopen| reopen.changes.agents[0].agent.conversation.conversation_id = None,
        |reopen| {
            reopen.changes.agents[0]
                .agent
                .conversation
                .runtime_generation = Some(4)
        },
        |reopen| reopen.changes.agents.clear(),
        |reopen| reopen.held.conversation.runtime_generation = None,
        |reopen| reopen.held.conversation.runtime_generation = Some(u64::MAX),
        |reopen| reopen.rows.clear(),
        |reopen| reopen.changes.next.runtime = None,
        |reopen| reopen.changes.next.runtime = Some(binding(3, "stopped")),
        |reopen| reopen.changes.next.runtime.as_mut().unwrap().boot_id = None,
        |reopen| {
            reopen
                .changes
                .next
                .runtime
                .as_mut()
                .unwrap()
                .provision_generation = None
        },
    ];
    for (at, change) in changes.into_iter().enumerate() {
        assert!(conflicts(attach(change)), "change {at}");
    }
}

/// A Sandbox that names its authority, and the custody of that credential.
fn credential() -> (Sandbox, CredentialCustody) {
    let mut sandbox = super::retained_decisions::sandbox();
    let named = authority(2, AT);
    sandbox.credential.current = Some(named.clone());
    sandbox.credential.pending = None;
    let custody = CredentialCustody {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        source: sandbox.credential.source.clone(),
        authority: named,
        source_is_valid: true,
        connection_matches: true,
    };
    (sandbox, custody)
}

#[test]
fn a_reopened_sandbox_keeps_its_credential() {
    let (before, custody) = credential();
    let named = authority(2, AT);
    let judge = |stored: &CredentialCustody, before: &Sandbox, after: &Sandbox| {
        require_kept_credential(stored, (before, after), &named)
    };
    assert!(judge(&custody, &before, &before).is_ok());
    let changes: [fn(&mut CredentialCustody); 6] = [
        |custody| custody.sandbox_id = SandboxId("another".into()),
        |custody| custody.owner = SubjectId("another".into()),
        |custody| {
            custody.source = SandboxCredentialSource::Provided {
                key_sha256: "b".repeat(64),
            }
        },
        |custody| custody.authority.generation = 1,
        |custody| custody.source_is_valid = false,
        |custody| custody.connection_matches = false,
    ];
    for change in changes {
        let (_, mut stored) = credential();
        change(&mut stored);
        assert!(conflicts(judge(&stored, &before, &before)));
    }
    let sandboxes: [fn(&mut Sandbox); 3] = [
        |sandbox| sandbox.credential.current = None,
        |sandbox| sandbox.credential.current = Some(authority(1, AT)),
        |sandbox| sandbox.credential.pending = Some(authority(3, AT)),
    ];
    for change in sandboxes {
        let mut moved = before.clone();
        change(&mut moved);
        // The reopened Sandbox names the same credential, and it is another one.
        assert!(conflicts(judge(&custody, &moved, &moved)));
        assert!(conflicts(judge(&custody, &before, &moved)));
    }
}

#[test]
fn an_agent_is_published_for_its_leg() {
    let attachment = doc! {"version": 1_i64};
    let named = Some(&attachment);
    assert!(matches!(
        reopened_agent(false, named, "update"),
        RetainedAgentPublication::UpdateTarget(Some(attached), "update") if *attached == attachment
    ));
    assert!(matches!(
        reopened_agent(true, None, "update"),
        RetainedAgentPublication::UpdateRollback(None, "update")
    ));
}

#[test]
fn a_pause_follows_exactly_the_published_batch() {
    let ctx = update(FencingRollback);
    let dispatch = batch(&ctx, 8, 'b');
    let credential = authority(2, AT);
    let publication = ImageUpdatePublication {
        dispatch: &dispatch,
        receipt_sha256: "receipt",
        custody: &(),
        credential: &credential,
        rollback: Some((fenced(&ctx), RollbackCause::Deadline)),
    };
    let handoff = published_update(&publication);
    assert_eq!(handoff.generation, 8);
    assert_eq!(handoff.runtime_id, dispatch.runtime_id);
    assert_eq!(handoff.boot_id, dispatch.receiver.boot_id);
    assert_eq!(handoff.dispatch_sha256, dispatch.payload_sha256);
    assert_eq!(handoff.receipt_sha256, "receipt");
    assert!(matches!(
        handoff.rollback,
        Some((_, RollbackCause::Deadline))
    ));
}

/// Record the companions of an update without a legacy Agent.
async fn record(calls: RevivePublicationCalls<Unanswered, (), u8>) -> Result<(), ApplyError> {
    let store = Unanswered::new(None).await;
    let (_, _, mut session) = unreachable_session().await;
    let (sandbox, custody) = credential();
    let input = ImageUpdateReopenCompanions {
        ctx: &update(Executing),
        before: &sandbox,
        after: &sandbox,
        authority: &custody.authority,
        custody: &(),
        rollback: false,
        legacy: vec![],
        tombstones: &[],
    };
    store
        .core
        .record_update_reopen(&store, &mut session, input, (&calls, &unrecorded()))
        .await
}

#[tokio::test]
async fn the_credential_is_checked_before_any_write() {
    // Every other step of `unread` panics.
    let mut calls = unread();
    calls.credential = |_, _, _, _| Box::pin(async { Ok(None) });
    assert!(conflicts(record(calls).await));
    let mut calls = unread();
    calls.credential = |_, _, sandbox, generation| {
        assert_eq!(
            (sandbox.id.as_str(), generation),
            (credential().0.id.as_str(), 2)
        );
        let (_, mut custody) = credential();
        custody.source_is_valid = false;
        Box::pin(async { Ok(Some(custody)) })
    };
    assert!(conflicts(record(calls).await));
    // A kept credential lets the next step run, and its refusal ends the record.
    let mut calls = unread();
    calls.credential = |_, _, _, _| Box::pin(async { Ok(Some(credential().1)) });
    calls.clear_tombstones = |_, _, _, fence, _| {
        assert_eq!(fence, update(Executing).lease.op_fence);
        Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::NotFound)) })
    };
    assert!(matches!(
        record(calls).await,
        Err(ApplyError::Domain(SandboxStoreError::NotFound))
    ));
}
