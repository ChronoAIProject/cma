//! Exercises the production orchestration, with effects recorded at its ports.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use cma_core_store::agent_capacity_recovery::worker::{
    control_evidence,
    rules::{activation_answer, ActivationAnswer},
    run, AcceptedWork,
};
use layer2_core::{
    sandbox::{
        agent_capacity_recovery::{
            activation::RecoveryActivation,
            ports::{
                CapacityRecoveryRuntime, ClaimOutcome, CommitOutcome, CompletedAttachment,
                RecoveryError,
            },
            state::{
                ConfirmedNativeState, OriginalOpenReceipt, RecoveryClaim, RecoveryConfirmation,
                RecoveryPhase, RecoveryRequest, RecoveryTarget, RecoveryWork,
            },
        },
        Agent, AgentWorkLease, RuntimeBinding,
    },
    AgentId,
};

const NOW: &str = "2026-11-11T00:00:00Z";

fn work() -> RecoveryWork {
    let request = RecoveryRequest {
        agent_id: AgentId("carrier-fixture".into()),
        creation_key: "original-creation".into(),
        creation_fingerprint: "a".repeat(64),
        failure_seq: 10_001,
        requested_at: NOW.into(),
    };
    RecoveryWork {
        format_version: 1,
        target: RecoveryTarget {
            agent_id: request.agent_id.clone(),
            creation_key: request.creation_key.clone(),
            creation_fingerprint: request.creation_fingerprint.clone(),
            conversation_id: "retained-native".into(),
            conversation_generation: 1,
            runtime: RuntimeBinding {
                boot_id: Some("b".repeat(32)),
                runtime_id: "original-runtime".into(),
                runtime_version: "test".into(),
                provision_generation: Some(3),
                bound_at: NOW.into(),
            },
            home_identity: "original-home".into(),
            original_open: OriginalOpenReceipt::new(
                format!("agent:{}:open:v1", request.agent_id),
                "c".repeat(64),
                NOW.into(),
            ),
            active_turn: None,
            input_sha256: "d".repeat(64),
        },
        request,
        phase: RecoveryPhase::Admitted,
        revision: 1,
        attempts: 0,
        next_fence: 8,
        lease: None,
        ready_at: NOW.into(),
        completed_at: None,
    }
}

fn agent() -> Agent {
    // Metadata-only fixture; source capture and native handshake are not stubbed.
    serde_json::from_value(serde_json::json!({
        "id": "carrier-fixture", "worktree_id": "worktree", "workspace_id": "workspace",
        "sandbox_id": "sandbox", "owner": "owner", "creation_key": "original-creation",
        "creation_fingerprint": "a".repeat(64),
        "profile": {"id": "profile", "revision": 1, "digest": "a".repeat(64),
            "content": {"isolated_agent": false, "model": "fixture", "thinking_effort": "high",
                "permission_level": "guarded", "skills": [], "system_prompt": ""}},
        "status": "failed", "conversation": {
            "preferences": {}, "managed_guidance_revision": 0,
            "observations": layer2_core::sandbox::AgentObservations::default(),
            "settings": null, "conversation_id": "retained-native", "runtime_generation": 1,
            "last_seq": 10001, "first_message": null, "active_turn": null,
            "operation": null, "queued_messages": []},
        "work": layer2_core::sandbox::AgentWorkState::settled(NOW.into()),
        "created_at": NOW, "updated_at": NOW, "origin": {"type": "manual"}, "revision": 10
    }))
    .unwrap()
}

#[derive(Clone, Copy, Default)]
enum Outcome {
    #[default]
    Recorded,
    Unknown,
    Abort,
    WrongReceipt,
    Refused,
    Full,
}
#[derive(Default)]
struct Fixture {
    events: Mutex<Vec<&'static str>>,
    completion: Outcome,
    reconciliation: Outcome,
    terminal: bool,
    completed: bool,
    claim_unknown: bool,
    deny_activation: bool,
    unavailable: bool,
    timeout: bool,
    wrong_confirmation: bool,
    wrong_request_time: bool,
    foreign_agent: bool,
    last_revision: bool,
    verified_control: bool,
}
impl Fixture {
    fn event(&self, event: &'static str) {
        self.events.lock().unwrap().push(event);
    }
    fn assert_events(&self, expected: &[&str]) {
        assert_eq!(*self.events.lock().unwrap(), expected);
    }
}
fn finished(claim: &RecoveryClaim, now: &str) -> RecoveryWork {
    let mut work = claim.work.clone();
    work.phase = RecoveryPhase::Completed;
    work.revision += 1;
    work.completed_at = Some(now.into());
    work.lease = None;
    work
}
fn result(
    outcome: Outcome,
    work: RecoveryWork,
) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
    Ok(match outcome {
        Outcome::Recorded => CommitOutcome::Recorded(work),
        Outcome::Unknown => CommitOutcome::Unknown,
        Outcome::Abort => CommitOutcome::KnownAbort,
        Outcome::Refused => return Err(RecoveryError::Conflict),
        Outcome::Full => return Err(RecoveryError::WorkspaceCapacityFull { limit: 1, live: 1 }),
        Outcome::WrongReceipt => {
            let mut wrong = work;
            wrong.next_fence += 1;
            CommitOutcome::Recorded(wrong)
        }
    })
}
#[async_trait::async_trait]
impl AcceptedWork for Fixture {
    async fn claim(
        &self,
        _: &RecoveryRequest,
        holder: &str,
        _: &str,
        expires: &str,
    ) -> Result<ClaimOutcome, RecoveryError> {
        self.event("claim");
        if self.claim_unknown {
            return Ok(ClaimOutcome::Unknown);
        }
        let mut work = work();
        if self.wrong_request_time {
            work.request.requested_at = "2026-11-11T00:00:01Z".into();
        }
        if self.completed {
            work.phase = RecoveryPhase::Completed;
            work.revision = 3;
            work.attempts = 1;
            work.completed_at = Some(NOW.into());
            return Ok(ClaimOutcome::Terminal(Box::new(work)));
        }
        if self.terminal {
            work.phase = RecoveryPhase::Superseded;
            return Ok(ClaimOutcome::Terminal(Box::new(work)));
        }
        work.phase = RecoveryPhase::Attaching;
        work.revision += 1;
        work.attempts += 1;
        work.lease = Some(AgentWorkLease {
            holder: holder.into(),
            fence: work.next_fence,
            expires_at: expires.into(),
        });
        work.next_fence += 1;
        if self.last_revision {
            work.revision = u64::MAX;
        }
        let mut agent = agent();
        if self.foreign_agent {
            agent.id = AgentId("another-agent".into());
        }
        Ok(ClaimOutcome::Claimed(Box::new(RecoveryClaim {
            work,
            agent,
        })))
    }
    async fn complete(
        &self,
        claim: &RecoveryClaim,
        _: &RecoveryConfirmation,
        now: &str,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.event("complete");
        result(self.completion, finished(claim, now))
    }
    async fn retry(
        &self,
        claim: &RecoveryClaim,
        now: &str,
        retry_at: &str,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.event("retry");
        assert!(retry_at > now);
        let lease = claim.work.lease.as_ref().unwrap();
        Ok(CommitOutcome::Recorded(claim.work.retry(
            &lease.holder,
            lease.fence,
            now,
            retry_at,
        )?))
    }
    async fn reconcile(
        &self,
        expected: &RecoveryWork,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.event("reconcile");
        result(self.reconciliation, expected.clone())
    }
    async fn activation(&self, _: &RecoveryWork) -> Result<RecoveryActivation, RecoveryError> {
        Err(RecoveryError::Unavailable)
    }
    async fn require_activation(&self, _: &RecoveryWork) -> Result<(), RecoveryError> {
        self.event("authorize_activation");
        if self.deny_activation {
            Err(RecoveryError::Unauthorized)
        } else {
            Ok(())
        }
    }
}
struct Attachment(Arc<Fixture>);
impl Drop for Attachment {
    fn drop(&mut self) {
        self.0.event("drop_attachment");
    }
}
struct Runtime(Arc<Fixture>);
impl std::ops::Deref for Runtime {
    type Target = Fixture;
    fn deref(&self) -> &Fixture {
        &self.0
    }
}
#[async_trait::async_trait]
impl CapacityRecoveryRuntime for Runtime {
    type Attachment = Attachment;
    async fn reattach_existing(
        &self,
        claim: &RecoveryClaim,
    ) -> Result<(Attachment, RecoveryConfirmation), RecoveryError> {
        self.event("restricted_attach");
        if self.timeout {
            std::future::pending::<()>().await;
        }
        if self.unavailable {
            return Err(RecoveryError::Unavailable);
        }
        let confirmation = RecoveryConfirmation {
            operation_key: claim.work.request.key()?,
            target: claim.work.target.clone(),
            authority_fence: claim.work.lease.as_ref().unwrap().fence
                + u64::from(self.wrong_confirmation),
            native_state: ConfirmedNativeState::Idle,
        };
        Ok((Attachment(self.0.clone()), confirmation))
    }
    fn has_verified_control(&self, _: &Attachment) -> bool {
        self.verified_control
    }
    async fn acknowledge(&self, _: Attachment, _: &RecoveryWork) -> Result<(), RecoveryError> {
        self.event("activate");
        Ok(())
    }
}
async fn execute(fixture: &Arc<Fixture>) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
    let at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(NOW).unwrap());
    run(
        fixture.as_ref(),
        &Runtime(fixture.clone()),
        &work().request,
        "worker",
        at,
    )
    .await
}

#[tokio::test(start_paused = true)]
async fn exact_completion_and_fresh_authority_precede_activation() {
    let fixture = Arc::new(Fixture::default());
    assert!(
        matches!(execute(&fixture).await.unwrap(), CommitOutcome::Recorded(work) if work.phase == RecoveryPhase::Completed)
    );
    fixture.assert_events(&[
        "claim",
        "restricted_attach",
        "complete",
        "authorize_activation",
        "activate",
        "drop_attachment",
    ]);
}

#[tokio::test(start_paused = true)]
async fn uncertain_completion_reconciles_without_repeating_mutation_or_attachment() {
    for reconciliation in [Outcome::Recorded, Outcome::Unknown, Outcome::WrongReceipt] {
        let fixture = Arc::new(Fixture {
            completion: Outcome::Unknown,
            reconciliation,
            ..Fixture::default()
        });
        let outcome = execute(&fixture).await;
        let mut expected = vec!["claim", "restricted_attach", "complete", "reconcile"];
        match reconciliation {
            Outcome::Recorded => {
                assert!(matches!(outcome.unwrap(), CommitOutcome::Recorded(_)));
                expected.extend(["authorize_activation", "activate"]);
            }
            Outcome::Unknown => assert_eq!(outcome.unwrap(), CommitOutcome::Unknown),
            _ => assert_eq!(outcome, Err(RecoveryError::InvalidEvidence)),
        }
        expected.push("drop_attachment");
        fixture.assert_events(&expected);
    }
}

#[tokio::test(start_paused = true)]
async fn aborted_refused_or_mismatched_completion_never_activates() {
    for completion in [
        Outcome::Abort,
        Outcome::Refused,
        Outcome::Full,
        Outcome::WrongReceipt,
    ] {
        let fixture = Arc::new(Fixture {
            completion,
            ..Fixture::default()
        });
        let outcome = execute(&fixture).await;
        match completion {
            Outcome::Abort => assert_eq!(outcome.unwrap(), CommitOutcome::KnownAbort),
            Outcome::Refused => assert_eq!(outcome, Err(RecoveryError::Conflict)),
            Outcome::Full => assert_eq!(
                outcome,
                Err(RecoveryError::WorkspaceCapacityFull { limit: 1, live: 1 })
            ),
            _ => assert_eq!(outcome, Err(RecoveryError::InvalidEvidence)),
        }
        fixture.assert_events(&["claim", "restricted_attach", "complete", "drop_attachment"]);
    }
}

#[tokio::test(start_paused = true)]
async fn changed_authority_or_unconfirmed_native_state_drops_without_activation() {
    for wrong_confirmation in [false, true] {
        let fixture = Arc::new(Fixture {
            wrong_confirmation,
            deny_activation: true,
            ..Fixture::default()
        });
        assert!(execute(&fixture).await.is_err());
        let mut expected = vec!["claim", "restricted_attach"];
        if !wrong_confirmation {
            expected.extend(["complete", "authorize_activation"]);
        }
        expected.push("drop_attachment");
        fixture.assert_events(&expected);
    }
}

#[tokio::test(start_paused = true)]
async fn unavailable_and_timeout_are_paced_without_input_or_activation() {
    for timeout in [false, true] {
        let fixture = Arc::new(Fixture {
            unavailable: true,
            timeout,
            ..Fixture::default()
        });
        assert!(
            matches!(execute(&fixture).await.unwrap(), CommitOutcome::Recorded(work) if work.phase == RecoveryPhase::Admitted)
        );
        fixture.assert_events(&["claim", "restricted_attach", "retry"]);
    }
}

#[tokio::test(start_paused = true)]
async fn uncertain_claim_and_superseded_work_make_no_runtime_call() {
    for terminal in [false, true] {
        let fixture = Arc::new(Fixture {
            terminal,
            claim_unknown: !terminal,
            ..Fixture::default()
        });
        assert!(execute(&fixture).await.is_ok());
        fixture.assert_events(&["claim"]);
    }
}

#[tokio::test(start_paused = true)]
async fn completed_work_without_activation_proof_cannot_report_activated_success() {
    let fixture = Arc::new(Fixture {
        completed: true,
        ..Fixture::default()
    });
    assert_eq!(execute(&fixture).await, Err(RecoveryError::Unavailable));
    fixture.assert_events(&["claim"]);
}

#[tokio::test(start_paused = true)]
async fn foreign_request_time_refuses_before_attachment() {
    for completed in [false, true] {
        let fixture = Arc::new(Fixture {
            completed,
            wrong_request_time: true,
            ..Fixture::default()
        });
        assert_eq!(execute(&fixture).await, Err(RecoveryError::Conflict));
        fixture.assert_events(&["claim"]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_claim_for_another_agent_refuses_before_attachment() {
    let fixture = Arc::new(Fixture {
        foreign_agent: true,
        ..Fixture::default()
    });
    assert_eq!(execute(&fixture).await, Err(RecoveryError::Conflict));
    fixture.assert_events(&["claim"]);
}

#[tokio::test(start_paused = true)]
async fn the_last_revision_has_no_completion() {
    let fixture = Arc::new(Fixture {
        last_revision: true,
        ..Fixture::default()
    });
    assert_eq!(execute(&fixture).await, Err(RecoveryError::InvalidEvidence));
    fixture.assert_events(&["claim", "restricted_attach", "drop_attachment"]);
}

#[test]
fn an_attachment_counts_only_while_the_activation_is_unchanged() {
    let before = agent();
    let mut after = before.clone();
    let kept = activation_answer(&before, &after, "attachment", |a, b| a == b);
    assert_eq!(kept, ActivationAnswer::Current("attachment"));
    after.revision += 1;
    let changed = activation_answer(&before, &after, "attachment", |a, b| a == b);
    assert_eq!(changed, ActivationAnswer::Changed);
}

#[test]
fn only_a_new_attachment_can_carry_a_verified_control() {
    let work = work();
    for verified_control in [false, true] {
        let fixture = Arc::new(Fixture {
            verified_control,
            ..Default::default()
        });
        let runtime = Runtime(fixture.clone());
        assert!(!control_evidence(
            &runtime,
            &CompletedAttachment::AlreadyActivated
        ));
        let attached = CompletedAttachment::Reattached {
            attachment: Attachment(fixture.clone()),
            confirmation: Box::new(RecoveryConfirmation {
                operation_key: work.request.key().unwrap(),
                target: work.target.clone(),
                authority_fence: 1,
                native_state: ConfirmedNativeState::Idle,
            }),
        };
        assert_eq!(control_evidence(&runtime, &attached), verified_control);
    }
}
