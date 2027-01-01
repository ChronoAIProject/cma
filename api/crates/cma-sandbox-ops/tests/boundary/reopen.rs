use std::sync::Mutex;

use cma_sandbox_ops::worker::lifecycle::{
    reopen_owned::{belongs_to_sandbox_reopen, ReopenAuthority, RetainedReopenBatch},
    reopen_rules::*,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::Agent;
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentReopenOutcome, CredentialPlan, ReopenAgent, Reopened,
    RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest, RestoreAndReopenBatchResponse,
    RuntimeIdentity,
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, AgentSlot, ConversationChannel,
    ConversationId, ConversationUpdate, ResourceReading, Result, RuntimeCredential, RuntimeHandle,
    RuntimeStatus, SandboxAdapter, SandboxSpec,
};

use super::retained_agent_fixture::agent_fixture;

#[test]
fn reopen_attempt_policy_rule() {
    assert_eq!(
        reopen_attempt_policy(
            ReopenAttempt::UpdateRollback {
                deadline_at_ms: 140
            },
            100
        ),
        (ReopenOperation::Update, false, 140),
    );
    assert_eq!(
        reopen_attempt_policy(ReopenAttempt::Revive, 100),
        (ReopenOperation::Revive, true, 100)
    );
}

#[test]
fn reopen_action_rule() {
    assert_eq!(
        reopen_action(ReopenOperation::Update, false),
        Some("update.rollback.restore_reopen_batch")
    );
    assert_eq!(reopen_action(ReopenOperation::Revive, false), None);
    assert_eq!(reopen_action(ReopenOperation::Other, true), None);
}

#[test]
fn reopen_admission_rule() {
    let facts = || ReopenAdmission {
        operation_matches: true,
        phase_matches: true,
        home_valid: true,
        now_ms: 90,
        lease_until_ms: 110,
        attempt_deadline_ms: 100,
        owner_epoch: 1,
        sandbox_id: "sandbox",
        generation: 1,
        boot_id: b"0123456789abcdef0123456789abcdef",
    };
    assert!(admits_reopen(facts()));
    assert!(!admits_reopen(ReopenAdmission {
        now_ms: 100,
        ..facts()
    }));
    assert!(!admits_reopen(ReopenAdmission {
        now_ms: 110,
        attempt_deadline_ms: 120,
        ..facts()
    }));
    assert!(!admits_reopen(ReopenAdmission {
        boot_id: b"0123456789abcdef0123456789abcdeF",
        ..facts()
    }));
}

#[test]
fn reopen_origin_rule() {
    assert!(reopen_origin_matches(2, "stored-key", "stored-key"));
    assert!(!reopen_origin_matches(0, "stored-key", "stored-key"));
    assert!(!reopen_origin_matches(2, "stored-key", "foreign-key"));
}

#[test]
fn reopen_slot_rule() {
    let slot = || ReopenSlot {
        sandbox_id: "sandbox",
        agent_id: "agent",
        paused: true,
        conversation: Some("original"),
    };
    assert!(admits_reopen_slot(
        slot(),
        "sandbox",
        "agent",
        "original",
        None
    ));
    assert!(!admits_reopen_slot(
        slot(),
        "sandbox",
        "agent",
        "original",
        Some("agent")
    ));
    assert!(!admits_reopen_slot(
        slot(),
        "sandbox",
        "agent",
        "replacement",
        None
    ));
}

#[test]
fn reopen_position_rule() {
    let expected = || ReopenPosition {
        agent_id: "agent",
        owner: "owner",
        workspace: "workspace",
        worktree: "worktree",
        revision: 1,
        conversation: Some("original"),
        sequence: 33,
        generation: Some(3),
    };
    assert!(reopen_position_matches(expected(), expected()));
    assert!(!reopen_position_matches(
        expected(),
        ReopenPosition {
            sequence: 34,
            ..expected()
        }
    ));
    assert!(!reopen_position_matches(
        expected(),
        ReopenPosition {
            owner: "replacement",
            ..expected()
        }
    ));
}

#[test]
fn reopen_custody_rule() {
    let claim = || ReopenClaim {
        fence: 4,
        operation_id: "operation",
        owner: "owner",
        deadline_ms: 100,
        epoch: 4,
    };
    assert_eq!(
        reopen_custody(claim(), claim(), true, true, 50, 80, 100),
        ReopenCustody::Current
    );
    assert_eq!(
        reopen_custody(claim(), claim(), true, true, 80, 80, 100),
        ReopenCustody::Changed
    );
    assert_eq!(
        reopen_custody(
            claim(),
            ReopenClaim {
                fence: 5,
                owner: "other",
                ..claim()
            },
            false,
            false,
            101,
            120,
            100
        ),
        ReopenCustody::StaleFence(5),
    );
}

#[test]
fn reopen_dispatch_rule() {
    assert!(reopen_dispatch_matches(
        ("handle", "digest"),
        ("handle", "digest")
    ));
    assert!(!reopen_dispatch_matches(
        ("handle", "digest"),
        ("handle", "changed")
    ));
    assert!(!reopen_dispatch_matches(
        ("handle", "digest"),
        ("changed", "digest")
    ));
}

#[test]
fn reopen_receiver_rule() {
    assert!(reopen_receiver_ready("boot", "boot", true, true, false));
    assert!(!reopen_receiver_ready(
        "boot",
        "replacement",
        true,
        true,
        false
    ));
    assert!(!reopen_receiver_ready("boot", "boot", true, true, true));
}

#[test]
fn reopen_participants_rule() {
    assert!(reopen_participants_match(2, 2, true));
    assert!(!reopen_participants_match(2, 3, true));
    assert!(!reopen_participants_match(2, 2, false));
}

#[test]
fn reopen_handle_rule() {
    assert!(reopen_handle_matches("original", "original"));
    assert!(!reopen_handle_matches("original", "replacement"));
}

#[test]
fn reopen_provenance_rule() {
    let receiver = || ReopenReceiver {
        sandbox: "sandbox",
        generation: 7,
        home: "home",
        boot: "boot",
        originating_fence: 4,
    };
    assert!(reopen_provenance_matches(Some(receiver()), receiver()));
    assert!(!reopen_provenance_matches(None, receiver()));
    assert!(!reopen_provenance_matches(
        Some(receiver()),
        ReopenReceiver {
            boot: "replacement",
            ..receiver()
        }
    ));
    assert!(!reopen_provenance_matches(
        Some(receiver()),
        ReopenReceiver {
            originating_fence: 5,
            ..receiver()
        }
    ));
}

struct RecordingAdapter {
    calls: Mutex<Vec<&'static str>>,
    status: RuntimeStatus,
    mismatch: bool,
    embedded_status: bool,
}

pub(super) fn image_reopen_adapter(status: RuntimeStatus) -> impl SandboxAdapter {
    RecordingAdapter {
        calls: Mutex::new(Vec::new()),
        status,
        mismatch: false,
        embedded_status: true,
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for RecordingAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("reopen must use the original runtime handle")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("reopen does not query resource usage")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("reopen does not tear down the runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("reopen must dispatch one batch: {retained_settings:?}")
    }

    async fn restore_and_reopen_batch(
        &self,
        runtime: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> Result<RestoreAndReopenBatchResponse> {
        self.calls.lock().unwrap().push("reopen");
        assert_eq!(runtime.as_str(), "retained-handle");
        let rt_op_id = if self.mismatch {
            "another-operation".into()
        } else {
            request.request.rt_op_id.clone()
        };
        let mut response = RestoreAndReopenBatchResponse::new(
            request.authority_fence,
            RestoreAndReopenBatchReceipt {
                rt_op_id,
                agents: request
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
        );
        if self.embedded_status {
            response.runtime_status = Some(self.status.clone());
        }
        Ok(response)
    }

    async fn runtime_status(&self, runtime: &RuntimeHandle) -> Result<RuntimeStatus> {
        self.calls.lock().unwrap().push("status");
        assert_eq!(runtime.as_str(), "retained-handle");
        Ok(self.status.clone())
    }
}

fn empty_batch(process: &RuntimeStatus) -> RetainedReopenBatch {
    batch(authority(&revive_lease(), process), None)
}

fn revive_lease() -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "reopen".into(),
        MajorOpKind::ReviveSandbox,
        "owner".into(),
        1,
    )
    .unwrap()
}

fn authority<'a>(lease: &'a ActiveOpLease, process: &RuntimeStatus) -> ReopenAuthority<'a> {
    ReopenAuthority {
        lease,
        originating_fence: lease.originating_fence(),
        owner_epoch: 1,
        runtime: RuntimeIdentity {
            sandbox_id: process.sandbox_id.clone(),
            home_identity: process.home_identity.clone(),
            generation: process.generation,
            boot_id: process.boot_id.clone(),
        },
        attempt: ReopenAttempt::Revive,
        now_ms: 2,
    }
}

fn batch(authority: ReopenAuthority<'_>, agent: Option<&Agent>) -> RetainedReopenBatch {
    let slots = agent
        .map(|agent| {
            (
                agent,
                ReopenAgent {
                    agent_id: AgentSlot::new(agent.id.to_string()),
                    conversation_id: ConversationId::new(
                        agent.conversation.conversation_id.clone().unwrap(),
                    ),
                    cwd: "/home/test/work".into(),
                    home: "/home/test/agent".into(),
                    launch: AgentProcessPlan {
                        program: "fixture-agent".into(),
                        args: Vec::new(),
                        env: Default::default(),
                    },
                },
            )
        })
        .into_iter()
        .collect();
    RetainedReopenBatch::new(
        authority,
        CredentialPlan {
            value: RuntimeCredential::new(""),
            custody_generation: None,
            github_route: None,
        },
        Vec::new(),
        slots,
    )
    .unwrap()
}

#[test]
fn original_key_follows_the_admitted_operation() {
    let (mut sandbox, status) = super::runtime_authority_fixture();
    let lease = revive_lease();
    let batch = batch(authority(&lease, &status), None);
    let key = &batch.request().request.rt_op_id;
    assert!(!belongs_to_sandbox_reopen(&sandbox, key, 1));
    sandbox.hydrate_operation_lease(Some(lease));
    assert!(belongs_to_sandbox_reopen(&sandbox, key, 1));
    assert!(!belongs_to_sandbox_reopen(&sandbox, key, 2));
    assert!(!belongs_to_sandbox_reopen(&sandbox, "foreign-key", 1));
}

#[tokio::test]
async fn publication_requires_the_original_participant() {
    let (sandbox, status) = super::runtime_authority_fixture();
    let mut original = agent_fixture();
    original.sandbox_id = sandbox.id;
    let lease = revive_lease();
    let handle = RuntimeHandle::new("retained-handle");
    let adapter = RecordingAdapter {
        calls: Mutex::default(),
        status: status.clone(),
        mismatch: false,
        embedded_status: false,
    };
    let mut advanced = original.clone();
    advanced.conversation.last_seq = 34;
    for observed in [&original, &advanced] {
        let batch = batch(authority(&lease, &status), Some(&original));
        let dispatch = batch.dispatch_identity(&handle).unwrap();
        let sent = batch.send(&adapter, &handle, &dispatch).await.unwrap();
        let result = sent.verify_publication(
            &authority(&lease, &status),
            &handle,
            std::slice::from_ref(observed),
        );
        if observed == &original {
            let verified = result.unwrap();
            assert_eq!(verified.outcomes()[0].0.last_seq, 33);
            assert!(verified.acknowledged_tombstones().is_empty());
            let attachment = verified.attachment_identity(&original.id).unwrap();
            assert_eq!(
                attachment.conversation_id.0.as_ref(),
                "conversation-lifecycle-queue"
            );
            assert_eq!(attachment.boot_id, status.boot_id);
            assert_eq!(attachment.stream_id, None);
        } else {
            assert_eq!(
                result.err(),
                Some(AdapterError::Rejected(
                    "retained reopen participant authority or output position changed".into()
                ))
            );
        }
    }
}

#[tokio::test]
async fn dispatch_refuses_changed_payload_before_provider_io() {
    let (_, status) = super::runtime_authority_fixture();
    let batch = empty_batch(&status);
    let handle = RuntimeHandle::new("retained-handle");
    let mut admitted = batch.dispatch_identity(&handle).unwrap();
    admitted.payload_sha256 = "d".repeat(64);
    let adapter = RecordingAdapter {
        calls: Mutex::default(),
        status,
        mismatch: false,
        embedded_status: false,
    };
    assert_eq!(
        batch.send(&adapter, &handle, &admitted).await.err(),
        Some(AdapterError::Rejected(
            "retained reopen differs from its admitted dispatch".into()
        ))
    );
    assert!(adapter.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn dispatch_confirms_the_receipt_before_requesting_status() {
    let (_, status) = super::runtime_authority_fixture();
    let handle = RuntimeHandle::new("retained-handle");
    for (mismatch, embedded_status, expected_calls) in [
        (true, false, &["reopen"][..]),
        (false, false, &["reopen", "status"][..]),
        (false, true, &["reopen"][..]),
    ] {
        let batch = empty_batch(&status);
        let admitted = batch.dispatch_identity(&handle).unwrap();
        let adapter = RecordingAdapter {
            calls: Mutex::default(),
            status: status.clone(),
            mismatch,
            embedded_status,
        };
        let result = batch.send(&adapter, &handle, &admitted).await;
        if mismatch {
            assert_eq!(
                result.err(),
                Some(AdapterError::Rejected(
                    "runtime reopen receipt does not match the admitted batch".into()
                ))
            );
        } else {
            assert_eq!(result.unwrap().receipt().authority_fence, 1);
        }
        assert_eq!(*adapter.calls.lock().unwrap(), expected_calls);
    }
}

#[tokio::test]
async fn retained_revive_send_uses_the_verified_receiver_and_preserves_refusals() {
    use cma_sandbox_ops::worker::lifecycle::{
        home_recovery::{confirmed_revive_send, revive_receiver_identity},
        support::RetainedEffectError,
    };
    use layer2_core::sandbox::SandboxStoreError;

    let (_, status) = super::runtime_authority_fixture();
    let batch = empty_batch(&status);
    let handle = RuntimeHandle::new("retained-handle");
    let dispatch = batch.dispatch_identity(&handle).unwrap();
    let identity = revive_receiver_identity(&batch, &status).unwrap();
    assert_eq!(identity.boot_id, status.boot_id);
    assert_eq!(identity.home_identity, status.home_identity);
    assert_eq!(identity.generation, status.generation);
    assert_eq!(identity.sandbox_id, status.sandbox_id);
    let mut foreign = status.clone();
    foreign.boot_id = "b".repeat(32);
    assert!(matches!(
        revive_receiver_identity(&batch, &foreign),
        Err(RetainedEffectError::Adapter(AdapterError::Rejected(message)))
            if message == "Revive payload receiver differs from verified boot"
    ));

    let adapter = RecordingAdapter {
        calls: Mutex::default(),
        status,
        mismatch: false,
        embedded_status: false,
    };
    let result =
        confirmed_revive_send(async { Ok(Some(batch.send(&adapter, &handle, &dispatch).await)) })
            .await
            .unwrap();
    assert_eq!(result.receipt().authority_fence, 1);
    assert_eq!(*adapter.calls.lock().unwrap(), ["reopen", "status"]);

    for refusal in [
        Ok(None),
        Err(SandboxStoreError::Conflict),
        Err(SandboxStoreError::NotFound),
    ] {
        assert!(matches!(
            confirmed_revive_send(std::future::ready(refusal)).await,
            Err(RetainedEffectError::CustodyLost)
        ));
    }
    assert!(matches!(
        confirmed_revive_send(std::future::ready(Err(SandboxStoreError::Unavailable(
            "stored check unavailable".into()
        )))).await,
        Err(RetainedEffectError::Adapter(AdapterError::Unavailable(message)))
            if message == "stored check unavailable"
    ));
    assert!(matches!(
        confirmed_revive_send(std::future::ready(Ok(Some(Err(
            AdapterError::AccessRevoked
        )))))
        .await,
        Err(RetainedEffectError::Adapter(AdapterError::AccessRevoked))
    ));
}

#[test]
fn retained_position_serialization_preserves_the_dispatch_payload() {
    use cma_sandbox_ops::worker::lifecycle::reopen_owned::RetainedAgentPosition;
    use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};

    let mut position = RetainedAgentPosition {
        id: AgentId("agent".into()),
        owner: SubjectId("owner".into()),
        workspace_id: WorkspaceId("workspace".into()),
        worktree_id: WorktreeId("worktree".into()),
        revision: 7,
        conversation_id: "conversation".into(),
        last_seq: 11,
        runtime_generation: None,
    };
    assert_eq!(
        serde_json::to_string(&position).unwrap(),
        r#"{"id":"agent","owner":"owner","workspace_id":"workspace","worktree_id":"worktree","revision":7,"conversation_id":"conversation","last_seq":11,"runtime_generation":null}"#,
    );
    position.runtime_generation = Some(23);
    assert_eq!(
        serde_json::to_string(&position).unwrap(),
        r#"{"id":"agent","owner":"owner","workspace_id":"workspace","worktree_id":"worktree","revision":7,"conversation_id":"conversation","last_seq":11,"runtime_generation":23}"#,
    );
}
