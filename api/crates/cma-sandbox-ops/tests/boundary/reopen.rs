use std::sync::Mutex;

use cma_sandbox_ops::worker::lifecycle::{
    reopen_owned::{ReopenAuthority, RetainedReopenBatch},
    reopen_rules::*,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer3_adapter::wire::v4::{
    CredentialPlan, RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest,
    RestoreAndReopenBatchResponse, RuntimeIdentity,
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, Result, RuntimeCredential, RuntimeHandle, RuntimeStatus, SandboxAdapter,
    SandboxSpec,
};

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
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("reopen must dispatch one batch")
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
                agents: Vec::new(),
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
    let lease = ActiveOpLease::successor(
        None,
        "reopen".into(),
        MajorOpKind::ReviveSandbox,
        "owner".into(),
        1,
    )
    .unwrap();
    RetainedReopenBatch::new(
        ReopenAuthority {
            lease: &lease,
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
        },
        CredentialPlan {
            value: RuntimeCredential::new(""),
            custody_generation: None,
            github_route: None,
        },
        Vec::new(),
        Vec::new(),
    )
    .unwrap()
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
