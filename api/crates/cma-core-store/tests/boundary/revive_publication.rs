use super::operation_phase::Unanswered;
use super::retained_decisions::{agent, sandbox};
use super::retained_revive_readback::{revive, unreachable_session};
use cma_core_store::retained_provider_readback::ReviveBatchDispatch;
use cma_core_store::sandbox_transactions::operation_completion_rules::terminal_replay;
use cma_core_store::sandbox_transactions::retained_agents::RetainedAgentCalls;
use cma_core_store::sandbox_transactions::revive_command_settlement::{
    PublishedRevive, RevivedCommandWrites,
};
use cma_core_store::sandbox_transactions::revive_publication::admission::{
    parking_operation, renewal_of, revive_fields, ReviveAdmissionCalls, ReviveCandidate,
};
use cma_core_store::sandbox_transactions::revive_publication::attachments::attachment_fields;
use cma_core_store::sandbox_transactions::revive_publication::rules::*;
use cma_core_store::sandbox_transactions::revive_publication::{
    current_revive, ready_agents, require_credential, revive_rows, revive_write,
    stored_predecessor, CredentialCustody, RevivePublicationCalls, ReviveReceipt, VerifiedRevive,
    PAUSE_PROOF,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::segment_response::ReadObservation;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, OperationResource};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::CommandFailure;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
    SandboxMutationGuard, SandboxStoreError,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentStatus, RuntimeBinding, Sandbox, SandboxCredentialAuthority,
    SandboxCredentialSource, SandboxEventKind, SandboxStatus,
};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use layer3_adapter::{AgentSlot, ConversationId, RuntimeHandle};
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};
use mongodb::{ClientSession, SessionCursor};
use std::collections::BTreeMap;

pub(super) const AT: &str = "2027-01-01T00:00:00Z";
const PREDECESSOR: &str = "op_revive_predecessor_operation";
const RECEIPT: ReviveReceipt<'static> = ReviveReceipt {
    dispatch_sha256: "dispatch",
    receipt_sha256: "receipt",
};

fn conflicts<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

fn is_corrupt<T>(result: Result<T, ApplyError>) -> bool {
    matches!(
        result,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    )
}

fn operation(kind: MajorOpKind, fence: u64) -> ActiveOpLease {
    let mut lease =
        ActiveOpLease::successor(None, "operation".into(), kind, "member".into(), 1_000).unwrap();
    lease.op_fence = fence;
    lease
}

pub(super) fn binding(generation: u64, boot: &str) -> RuntimeBinding {
    RuntimeBinding {
        boot_id: Some(boot.into()),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(generation),
        bound_at: AT.into(),
    }
}

/// A paused Sandbox that this operation parked.
fn paused(lease: ActiveOpLease) -> Sandbox {
    let mut paused = sandbox();
    paused.status = SandboxStatus::Paused;
    paused.retired_at = None;
    paused.lifecycle.runtime_generation_high_water = 3;
    paused.lifecycle.suspended_runtime = Some(Box::new(binding(3, "stopped")));
    paused.hydrate_operation_lease(Some(lease));
    paused
}

pub(super) fn authority(generation: u64, expires_at: &str) -> SandboxCredentialAuthority {
    SandboxCredentialAuthority {
        generation,
        provider_key_id: "key".into(),
        provider_state_version: 1,
        issued_at: "2026-09-05T00:00:00Z".into(),
        expires_at: expires_at.into(),
        grant_fingerprint: "a".repeat(64),
    }
}

pub(super) fn unwritten<T>(what: &str) -> T {
    panic!("{what}")
}

impl RevivedCommandWrites for Unanswered {
    fn settle_trigger<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _revive: PublishedRevive<'a>,
        _parent: &'a Document,
        _published_at: &'a str,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        unwritten("no command is settled")
    }

    fn settle_agent<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _revive: PublishedRevive<'a>,
        _agent: &'a AgentId,
        _failure: Option<CommandFailure>,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        unwritten("no command is settled")
    }
}

/// Without a server no step of another owner is reached.
pub(super) fn unread() -> RevivePublicationCalls<Unanswered, (), u8> {
    RevivePublicationCalls {
        agents: RetainedAgentCalls {
            read_agent: |_| unwritten("no Agent was read"),
            publish: |_, _, _| unwritten("no Agent is written"),
            read_log: |_, _, _| unwritten("no log was read"),
            append: |_, _, _, _| unwritten("no log is written"),
        },
        keep_receiver: |_, _, _| unwritten("no Sandbox is written"),
        carry_owner_stop: |_, _, _| unwritten("no stop is carried"),
        credential: |_, _, _, _| unwritten("no credential was read"),
        clear_tombstones: |_, _, _, _, _| unwritten("no directory is cleared"),
        append_event: |_, _, _, _, _| unwritten("no event is written"),
        wake: |_, _, _| unwritten("nobody is woken"),
    }
}

async fn publish(ctx: &OperationContext) -> Result<Confirmed<()>, SandboxStoreError> {
    let store = Unanswered::new(None).await;
    store
        .core
        .publish_retained_revive(
            &store,
            ctx,
            RECEIPT,
            None::<(&(), &SandboxCredentialAuthority)>,
            |_| unwritten("no Sandbox was read"),
            &unread(),
        )
        .await
}

fn admission() -> ReviveAdmissionCalls<(), &'static str> {
    ReviveAdmissionCalls {
        read_agent: |_| unwritten("no Agent was read"),
        read_row: |(), _, _| Box::pin(async { Ok(doc! {}) }),
        operation_fields: |row, next, epoch| {
            assert_eq!(row.get_str("_id").unwrap(), "sandbox");
            Ok(doc! {"revision": next.revision as i64, "op_owner_epoch": epoch as i64})
        },
        pause_proof: |_, _, predecessor| Ok(predecessor.map(|_| "proof")),
        immutable_image: |image| image == "image",
        stage: |(), _, _| unwritten("nothing is staged"),
    }
}

/// An Agent that reopens under the third generation of its runtime.
pub(super) fn reopened(status: AgentStatus) -> (Agent, SandboxLifecycleAgentMutation) {
    let mut previous = agent();
    previous.status = AgentStatus::Paused;
    let mut next = previous.clone();
    next.status = status;
    next.revision += 1;
    next.conversation.conversation_id = Some("conversation".into());
    next.conversation.runtime_generation = Some(5);
    let change = SandboxLifecycleAgentMutation {
        expected_revision: previous.revision,
        agent: next,
        logs: vec![AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: status,
        }],
    };
    (previous, change)
}

fn mutation(agents: Vec<SandboxLifecycleAgentMutation>) -> SandboxLifecycleMutation {
    let mut active = sandbox();
    active.status = SandboxStatus::Active;
    active.retired_at = None;
    active.runtime = Some(binding(3, "started"));
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&active),
        sandbox: active,
        agents,
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: AT.into(),
        events: vec![SandboxEventKind::StatusChanged {
            from: SandboxStatus::Reviving,
            to: SandboxStatus::Active,
        }],
    }
}

pub(super) fn answer() -> HostedAttachmentIdentity {
    HostedAttachmentIdentity {
        runtime: RuntimeHandle::new("runtime"),
        slot: AgentSlot(agent().id.as_str().into()),
        authority_fence: 8,
        boot_id: "started".into(),
        rt_op_id: "attach".into(),
        conversation_id: ConversationId::new("conversation"),
        stream_id: None,
    }
}

fn attached(
    changed: impl FnOnce(&mut HostedAttachmentIdentity),
) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let (previous, change) = reopened(AgentStatus::Ready);
    let mut proof = answer();
    changed(&mut proof);
    attachment_fields(
        &[doc! {}],
        std::slice::from_ref(&previous),
        &mutation(vec![change]),
        vec![(previous.id.clone(), proof)],
    )
}

#[test]
fn a_retried_revive_keeps_its_parking_operation() {
    use MajorOpKind::{PauseSandbox, ProvisionSandbox, ReviveSandbox, UpdateSandboxImage};
    use OpExecPhase::{Executing, FencingRollback};
    let of = |status, kind, phase| revive_predecessor(status, Some((kind, phase)));
    let paused_status = SandboxStatus::Paused;
    for (kind, phase, expected) in [
        (PauseSandbox, FencingRollback, Predecessor::Current),
        (UpdateSandboxImage, Executing, Predecessor::Current),
        (ReviveSandbox, Executing, Predecessor::Current),
        (ReviveSandbox, FencingRollback, Predecessor::Stored),
        (ProvisionSandbox, Executing, Predecessor::Nothing),
    ] {
        assert_eq!(of(paused_status, kind, phase), expected);
        assert_eq!(of(SandboxStatus::Active, kind, phase), Predecessor::Nothing);
    }
    assert_eq!(
        revive_predecessor(paused_status, None),
        Predecessor::Nothing
    );

    // The lease of the parent parked the Agents.
    let pause = operation(PauseSandbox, 4);
    let read = parking_operation(&doc! {}, &paused(pause.clone())).unwrap();
    assert_eq!(read, Some(pause.clone()));

    // After a rolled back Revive its row still names the parking operation.
    let mut failed = operation(ReviveSandbox, 6);
    failed.phase = FencingRollback;
    let mut failed = serde_json::to_value(failed).unwrap();
    failed["admitted_fence"] = 5.into();
    let source = paused(serde_json::from_value(failed).unwrap());
    let stored = |value: Bson| doc! {PREDECESSOR: value};
    let encoded = |lease: &ActiveOpLease| stored(serialize_to_bson(lease).unwrap());
    let read = parking_operation(&encoded(&pause), &source).unwrap();
    assert_eq!(read, Some(pause));
    assert_eq!(
        parking_operation(&stored(Bson::Null), &source).unwrap(),
        None
    );
    assert!(conflicts(parking_operation(&doc! {}, &source)));
    assert!(is_corrupt(parking_operation(
        &stored("lease".into()),
        &source
    )));
    for foreign in [operation(PauseSandbox, 5), operation(ReviveSandbox, 4)] {
        assert!(conflicts(parking_operation(&encoded(&foreign), &source)));
    }
}

#[test]
fn only_an_earlier_pause_or_update_parked_the_agents() {
    use MajorOpKind::{PauseSandbox, ReviveSandbox, UpdateSandboxImage};
    assert!(parked_before_revive(PauseSandbox, 4, 5));
    assert!(parked_before_revive(UpdateSandboxImage, 4, 5));
    assert!(!parked_before_revive(PauseSandbox, 5, 5));
    assert!(!parked_before_revive(ReviveSandbox, 4, 5));
}

#[test]
fn a_revive_keeps_only_an_immutable_image() {
    assert_eq!(pinned_image(Some("image"), |_| true), Some("image"));
    assert_eq!(pinned_image(Some("image"), |_| false), None);
    assert_eq!(pinned_image(None, |_| unwritten("no image")), None);
}

#[test]
fn only_a_managed_credential_is_renewed() {
    use CredentialRenewal::{Keep, Refuse, Renew};
    for (managed, current, deadline, scope_floor, expected) in [
        (false, None, -1, 7, Keep),
        (true, Some((Some(11), 8)), 10_999, 7, Keep),
        (true, Some((Some(10), 8)), 10_999, 7, Renew),
        (true, None, 10_999, 0, Renew),
        (true, Some((None, 8)), 10_999, 7, Renew),
        (true, Some((Some(11), 7)), 10_999, 7, Renew),
        (true, Some((Some(11), 8)), -1, 7, Refuse),
        (true, Some((Some(11), 0)), 10_999, 0, Keep),
    ] {
        assert_eq!(
            credential_renewal(managed, current, deadline, scope_floor),
            expected
        );
    }

    let mut source = paused(operation(MajorOpKind::PauseSandbox, 4));
    source.credential.current = Some(authority(1, "1970-01-01T00:00:11Z"));
    assert_eq!(renewal_of(&source, 10_999).unwrap(), None);
    let renewal = serialize_to_document(&renewal_of(&source, 11_000).unwrap()).unwrap();
    assert_eq!(renewal.get_i64("generation").unwrap(), 2);
    assert!(conflicts(renewal_of(&source, -1)));
    source.credential.source = SandboxCredentialSource::Provided {
        key_sha256: "b".repeat(64),
    };
    assert_eq!(renewal_of(&source, -1).unwrap(), None);
}

struct Unanswerable;

impl ReadObservation for Unanswerable {
    async fn next(
        &mut self,
        _cursor: &mut SessionCursor<Document>,
        _session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        unwritten("the query was not answered")
    }

    fn complete(&mut self) {
        unwritten("an unanswered read is not complete")
    }
}

#[tokio::test]
async fn only_the_requested_plan_is_staged() {
    let current = paused(operation(MajorOpKind::PauseSandbox, 4));
    let mut other = current.clone();
    other.revision += 1;
    assert!(planned_revive_matches(&current, &current, |a, b| a == b));
    assert!(!planned_revive_matches(&other, &current, |a, b| a == b));

    // A Sandbox without an admitted transition is refused before its Agents are read.
    let (_, store, mut session) = unreachable_session().await;
    let lease = operation(MajorOpKind::ReviveSandbox, 5);
    let staged = store
        .stage_runtime_transition(
            &(),
            &mut session,
            (&current, &other),
            (&lease, 3),
            |_| Unanswerable,
            &admission(),
        )
        .await;
    assert!(conflicts(staged));
}

#[test]
fn an_admitted_revive_stores_its_whole_plan() {
    let pause = operation(MajorOpKind::PauseSandbox, 4);
    let current = paused(pause.clone());
    let mut next = current.clone();
    next.revision += 1;
    next.lifecycle.runtime_generation_high_water = 4;
    let lease = operation(MajorOpKind::ReviveSandbox, 5);
    let row = doc! {"_id": "sandbox"};
    let revive = ReviveCandidate {
        current: &current,
        row: &row,
        next: &next,
        lease: &lease,
        owner_epoch: 3,
    };
    let mut fields = revive_fields(revive, &admission()).unwrap();
    let renewal = fields.remove("op_revive_credential_renewal").unwrap();
    assert_eq!(
        renewal
            .as_document()
            .unwrap()
            .get_i64("generation")
            .unwrap(),
        2
    );
    assert_eq!(
        fields,
        doc! {
            "revision": 8_i64,
            "op_owner_epoch": 3_i64,
            PREDECESSOR: serialize_to_bson(&pause).unwrap(),
            PAUSE_PROOF: "proof",
            "runtime_generation": 4_i64,
            "runtime_image": "image",
        }
    );

    // Without a fixed image no other step of the plan is asked.
    let mut calls = admission();
    calls.immutable_image = |_| false;
    calls.operation_fields = |_, _, _| unwritten("a moving image is refused first");
    assert!(conflicts(revive_fields(revive, &calls)));
}

#[test]
fn only_an_executing_revive_is_published() {
    use MajorOpKind::{PauseSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};
    let sandbox = OperationResource::Sandbox;
    let agent = OperationResource::Agent("agent".into());
    let workspace = OperationResource::Workspace("workspace".into());
    assert!(revive_publishes(&sandbox, ReviveSandbox, Executing));
    assert!(!revive_publishes(&sandbox, ReviveSandbox, FencingRollback));
    assert!(!revive_publishes(&sandbox, PauseSandbox, Executing));
    for resource in [agent, workspace] {
        for phase in [Executing, FencingRollback] {
            assert!(!revive_publishes(&resource, ReviveSandbox, phase));
        }
    }
}

#[tokio::test]
async fn a_foreign_operation_publishes_nothing() {
    let mut child = revive();
    child.resource = OperationResource::Agent("agent".into());
    let mut part = revive();
    part.resource = OperationResource::Workspace("workspace".into());
    let mut pause = revive();
    pause.lease.op_kind = MajorOpKind::PauseSandbox;
    let mut ending = revive();
    ending.lease.phase = OpExecPhase::FencingRollback;
    for foreign in [child, part, pause, ending] {
        assert_eq!(publish(&foreign).await, Ok(Confirmed::Superseded));
    }
}

#[tokio::test]
async fn an_unanswered_read_publishes_nothing() {
    assert!(matches!(
        publish(&revive()).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(terminal_replay(Some(doc! {})), Confirmed::Replayed(()));
    assert_eq!(terminal_replay(None::<Document>), Confirmed::Superseded);
}

#[test]
fn a_replay_repeats_the_dispatch_and_the_answer() {
    let rows = revive_rows(&revive(), RECEIPT).unwrap();
    assert_eq!(rows.current.get_str("status").unwrap(), "reviving");
    assert_eq!(rows.current.get_array("$and").unwrap().len(), 1);
    assert!(!rows.current.contains_key("op_revive_receipt_sha256"));
    assert_eq!(rows.replay.get_str("status").unwrap(), "active");
    assert_eq!(
        rows.replay
            .get_str("op_revive_dispatch.payload_sha256")
            .unwrap(),
        "dispatch"
    );
    assert_eq!(
        rows.replay.get_str("op_revive_receipt_sha256").unwrap(),
        "receipt"
    );
    assert!(!rows.replay.contains_key("$and"));
}

#[test]
fn an_agent_belongs_to_the_revived_sandbox() {
    let parent = ("sandbox", "owner");
    assert!(revived_agent_is_own(parent, parent));
    assert!(!revived_agent_is_own(("other", "owner"), parent));
    assert!(!revived_agent_is_own(("sandbox", "other"), parent));
}

#[test]
fn the_answer_is_compared_with_the_rows_that_were_read() {
    let ctx = revive();
    let current = sandbox();
    let dispatch = ReviveBatchDispatch {
        runtime_id: "runtime".into(),
        boot_id: "started".into(),
        home_identity: "home".into(),
        payload_sha256: "dispatch".into(),
        tombstones: Vec::new(),
    };
    let row = doc! {"op_lease": serialize_to_document(&ctx.lease).unwrap()};
    let read = current_revive(&ctx, &row, &current, &[agent()], &dispatch).unwrap();
    assert_eq!(read.lease, ctx.lease);
    assert_eq!(read.sandbox, current);
    assert_eq!(read.agents, [agent()]);
    assert_eq!(read.runtime, RuntimeHandle::new("runtime"));
    assert_eq!(read.receiver.sandbox_id, ctx.resource_id());
    assert_eq!(read.receiver.generation, ctx.runtime_generation);
    assert_eq!(read.receiver.home_identity, "home");
    assert_eq!(read.receiver.boot_id, "started");
    assert_eq!(read.credential_renewal, None);
    for unreadable in [doc! {}, doc! {"op_lease": {}}] {
        assert!(is_corrupt(current_revive(
            &ctx,
            &unreadable,
            &current,
            &[],
            &dispatch
        )));
    }
}

#[test]
fn a_publication_needs_the_stored_predecessor() {
    let pause = operation(MajorOpKind::PauseSandbox, 4);
    let row = doc! {PREDECESSOR: serialize_to_bson(&pause).unwrap()};
    assert_eq!(stored_predecessor(&row).unwrap(), Some(pause));
    assert_eq!(
        stored_predecessor(&doc! {PREDECESSOR: Bson::Null}).unwrap(),
        None
    );
    assert!(conflicts(stored_predecessor(&doc! {})));
    assert!(is_corrupt(stored_predecessor(&doc! {PREDECESSOR: "lease"})));
}

#[test]
fn a_publication_stores_its_answer_and_clears_the_trigger() {
    let (previous, change) = reopened(AgentStatus::Ready);
    let verified = VerifiedRevive {
        mutation: mutation(vec![change]),
        tombstones: vec![RetainedDirectoryTombstone {
            home_identity: "home".into(),
            incarnation_id: "incarnation".into(),
            path: "work".into(),
        }],
        attachments: Vec::new(),
        reopened: None,
    };
    let attachments = attached(|_| ()).unwrap();
    let (update, companion) = revive_write(
        RECEIPT,
        &sandbox(),
        &verified,
        &attachments,
        doc! {"status": "active"},
    )
    .unwrap();
    assert_eq!(
        update,
        doc! {
            "$set": {"status": "active"},
            "$unset": {"op_revive_trigger_command_id": ""},
        }
    );
    assert_eq!(
        companion.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "dispatch_sha256",
            "receipt_sha256",
            "agents",
            "attachments",
            "tombstones",
            "events",
            "previous_revision",
        ]
    );
    assert_eq!(companion.get_str("dispatch_sha256").unwrap(), "dispatch");
    assert_eq!(companion.get_str("receipt_sha256").unwrap(), "receipt");
    assert_eq!(companion.get_i64("previous_revision").unwrap(), 7);
    assert_eq!(companion.get_array("tombstones").unwrap().len(), 1);
    assert_eq!(companion.get_array("events").unwrap().len(), 1);
    assert_eq!(
        companion.get_array("attachments").unwrap(),
        &vec![Bson::from(doc! {
            "agent_id": previous.id.as_str(),
            "runtime_attachment": attachments[&previous.id].clone(),
        })]
    );
    let agents = companion.get_array("agents").unwrap();
    assert_eq!(agents[0].as_array().unwrap().len(), 3);
}

#[test]
fn exactly_the_ready_agents_are_attached() {
    assert!(attachment_matches_status(true, AgentStatus::Ready));
    assert!(!attachment_matches_status(false, AgentStatus::Ready));
    assert!(attachment_matches_status(false, AgentStatus::Failed));
    assert!(!attachment_matches_status(true, AgentStatus::Failed));

    let ready = reopened(AgentStatus::Ready).1;
    let failed = reopened(AgentStatus::Failed).1;
    assert_eq!(ready_agents(&[failed, ready]), [agent().id]);

    let mut first = reopened(AgentStatus::Ready).1;
    first.agent.id = AgentId("ready-first".into());
    let mut failed = reopened(AgentStatus::Failed).1;
    failed.agent.id = AgentId("failed-middle".into());
    let mut last = reopened(AgentStatus::Ready).1;
    last.agent.id = AgentId("ready-last".into());
    assert_eq!(
        ready_agents(&[first, failed, last]),
        [AgentId("ready-first".into()), AgentId("ready-last".into())]
    );
}

#[test]
fn an_owner_stop_needs_its_whole_evidence() {
    assert_eq!(
        owner_stop_evidence(Some(1), Some("pause"), Some('p')),
        Some((1, "pause", 'p'))
    );
    assert_eq!(
        owner_stop_evidence(None::<u8>, Some("pause"), Some('p')),
        None
    );
    assert_eq!(owner_stop_evidence(Some(1), None::<u8>, Some('p')), None);
    assert_eq!(
        owner_stop_evidence(Some(1), Some("pause"), None::<u8>),
        None
    );
}

#[test]
fn only_the_credential_in_custody_is_published() {
    let current = sandbox();
    let named = authority(2, AT);
    let mut next = current.clone();
    next.credential.current = Some(named.clone());
    let judge = |next: &Sandbox, changed: fn(&mut CredentialCustody)| {
        let mut custody = CredentialCustody {
            sandbox_id: current.id.clone(),
            owner: current.owner.clone(),
            source: current.credential.source.clone(),
            authority: named.clone(),
            source_is_valid: true,
            connection_matches: true,
        };
        changed(&mut custody);
        require_credential(&custody, (&current, next), &named)
    };
    assert!(judge(&next, |_| ()).is_ok());
    let changes: [fn(&mut CredentialCustody); 6] = [
        |custody| custody.sandbox_id = layer2_core::SandboxId("other".into()),
        |custody| custody.owner = layer2_core::SubjectId("other".into()),
        |custody| {
            custody.source = SandboxCredentialSource::Provided {
                key_sha256: "b".repeat(64),
            }
        },
        |custody| custody.authority.generation = 1,
        |custody| custody.source_is_valid = false,
        |custody| custody.connection_matches = false,
    ];
    for changed in changes {
        assert!(conflicts(judge(&next, changed)));
    }
    assert!(conflicts(judge(&current, |_| ())));
    next.credential.current = Some(authority(1, AT));
    assert!(conflicts(judge(&next, |_| ())));
}

#[test]
fn a_receiver_needs_a_positive_generation() {
    assert_eq!(attached_generation(Some(3)), Some(3));
    assert_eq!(attached_generation(Some(0)), None);
    assert_eq!(attached_generation(None), None);
}

#[test]
fn a_conversation_never_falls_behind_its_runtime() {
    assert_eq!(next_conversation_generation(Some(4), 3), Some(5));
    assert_eq!(next_conversation_generation(Some(4), 9), Some(9));
    assert_eq!(next_conversation_generation(Some(0), 3), None);
    assert_eq!(next_conversation_generation(Some(u64::MAX), 3), None);
    assert_eq!(next_conversation_generation(None, 3), None);
}

#[test]
fn the_first_named_agent_must_have_a_stored_row() {
    let (previous, change) = reopened(AgentStatus::Ready);
    let mut duplicate = change.clone();
    duplicate.agent.status = AgentStatus::Failed;
    let mutation = mutation(vec![change, duplicate]);
    let answers = || vec![(previous.id.clone(), answer())];
    let mut other = previous.clone();
    other.id = AgentId("other".into());
    let current = [other, previous.clone()];
    let rows = [doc! {}, doc! {}];
    assert!(attachment_fields(&rows, &current, &mutation, answers()).is_ok());
    assert!(conflicts(attachment_fields(
        &rows[..1],
        &current,
        &mutation,
        answers()
    )));
    assert!(conflicts(attachment_fields(
        &rows,
        &current[..1],
        &mutation,
        answers()
    )));
}

#[test]
fn a_receiver_is_attached_only_with_its_whole_proof() {
    let own = attached(|_| ()).unwrap();
    assert_eq!(
        own.values().collect::<Vec<_>>(),
        [&doc! {
            "version": 1_i64,
            "runtime_id": "runtime",
            "provision_generation": 3_i64,
            "boot_id": "started",
            "rt_op_id": "attach",
            "authority_fence": 8_i64,
            "conversation_id": "conversation",
            "conversation_generation": 5_i64,
            "stream_id": Bson::Null,
        }]
    );
    let changes: [fn(&mut HostedAttachmentIdentity); 6] = [
        |proof| proof.runtime = RuntimeHandle::new("other"),
        |proof| proof.slot = AgentSlot("other".into()),
        |proof| proof.authority_fence = 0,
        |proof| proof.boot_id = "stopped".into(),
        |proof| proof.rt_op_id.clear(),
        |proof| proof.conversation_id = ConversationId::new("other"),
    ];
    for changed in changes {
        assert!(conflicts(attached(changed)));
    }

    let (previous, failed) = reopened(AgentStatus::Failed);
    let rows = [doc! {}];
    let paused = std::slice::from_ref(&previous);
    let answers = |id: &AgentId| vec![(id.clone(), answer())];
    assert!(conflicts(attachment_fields(
        &rows,
        paused,
        &mutation(vec![failed]),
        answers(&previous.id),
    )));
    let ready = || mutation(vec![reopened(AgentStatus::Ready).1]);
    assert!(conflicts(attachment_fields(
        &rows,
        paused,
        &ready(),
        answers(&AgentId("other".into())),
    )));
    assert!(conflicts(attachment_fields(
        &[],
        &[],
        &ready(),
        answers(&previous.id),
    )));
}

#[test]
fn an_agent_is_attached_once() {
    assert!(is_first_attachment(None::<u8>));
    assert!(!is_first_attachment(Some(1)));

    let (previous, change) = reopened(AgentStatus::Ready);
    let twice = vec![
        (previous.id.clone(), answer()),
        (previous.id.clone(), answer()),
    ];
    assert!(conflicts(attachment_fields(
        &[doc! {}],
        std::slice::from_ref(&previous),
        &mutation(vec![change]),
        twice,
    )));
}

#[test]
fn only_an_own_agent_is_attached() {
    let answer = AnsweredAgent {
        agent: "agent",
        runtime: "runtime",
        boot: "boot",
        fence: 1,
        operation: "attach",
        conversation: "conversation",
    };
    let reopened = ReopenedAgent {
        agent: "agent",
        status: AgentStatus::Ready,
        conversation: Some("conversation"),
        conversation_generation: Some(5),
        runtime: "runtime",
        boot: Some("boot"),
    };
    let attached = |agent, generation| {
        own_attachment_is_proved(agent, ("sandbox", "owner"), answer, reopened, generation)
    };
    assert!(attached(("sandbox", "owner"), 5));
    assert!(!attached(("other", "owner"), 5));
    assert!(!attached(("sandbox", "other"), 5));
    assert!(!attached(("sandbox", "owner"), 6));
}
