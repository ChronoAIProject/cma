use cma_sandbox_ops::native_retire::{
    classify_retirement_admission, retirement_time, terminal_agent, RetireAdmission, RetireRequest,
    RetirementOutcome, RetirementReceipt,
};
use cma_sandbox_ops::retirement_rules::{
    retirement_identity_field, retirement_request_allowed, terminal_work_fence,
};
use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{AgentLogKind, AgentStatus};
use layer2_core::{SandboxId, SubjectId};
use std::time::Duration;

#[test]
fn retirement_identity_field_rule() {
    assert!(retirement_identity_field(1, true, false));
    assert!(retirement_identity_field(512, true, false));
    assert!(!retirement_identity_field(0, true, false));
    assert!(!retirement_identity_field(513, true, false));
    assert!(!retirement_identity_field(1, false, false));
    assert!(!retirement_identity_field(1, true, true));
}

#[test]
fn retirement_request_allowed_rule() {
    assert!(retirement_request_allowed(0, true, true, true, true));
    assert!(!retirement_request_allowed(-1, true, true, true, true));
    assert!(!retirement_request_allowed(0, false, true, true, true));
    assert!(!retirement_request_allowed(0, true, false, true, true));
    assert!(!retirement_request_allowed(0, true, true, false, true));
    assert!(!retirement_request_allowed(0, true, true, true, false));
}

#[test]
fn terminal_work_fence_rule() {
    assert_eq!(terminal_work_fence(9, 11), Some(12));
    assert_eq!(terminal_work_fence(11, 9), Some(12));
    assert_eq!(terminal_work_fence(0, 0), Some(1));
    assert_eq!(terminal_work_fence(u64::MAX - 1, 0), Some(u64::MAX));
    assert_eq!(terminal_work_fence(9, u64::MAX), None);
    assert_eq!(terminal_work_fence(u64::MAX, 9), None);
}

#[test]
fn admission_qualifies_every_request_field() {
    let sandbox_id = SandboxId("sandbox".into());
    let owner = SubjectId::new("owner");
    let long = "é".repeat(256);
    let too_long = format!("{long}x");
    let request = cma_sandbox_domain::retirement_seal::RetireRequest {
        sandbox_id: &sandbox_id,
        owner: &owner,
        op_id: "retire",
        member: &long,
        now_ms: 0,
    };
    assert!(matches!(
        classify_retirement_admission(&request, SandboxStatus::Active, None),
        Ok(RetireAdmission::Seal(lease)) if lease.owner_member == long
    ));
    assert!(matches!(
        classify_retirement_admission(&request, SandboxStatus::Retired, None),
        Ok(RetireAdmission::Replay)
    ));
    let empty_sandbox = SandboxId(String::new());
    let untrimmed_owner = SubjectId::new("owner ");
    for invalid in [
        RetireRequest {
            sandbox_id: &empty_sandbox,
            ..request
        },
        RetireRequest {
            owner: &untrimmed_owner,
            ..request
        },
        RetireRequest {
            op_id: "ret\u{0085}ire",
            ..request
        },
        RetireRequest {
            member: &too_long,
            ..request
        },
        RetireRequest {
            now_ms: -1,
            ..request
        },
    ] {
        assert!(matches!(
            classify_retirement_admission(&invalid, SandboxStatus::Retired, None),
            Err(SandboxStoreError::InvalidTransaction(
                "retirement request identity or time is invalid"
            ))
        ));
    }
}

#[test]
fn retirement_time_keeps_the_exact_retention_offset() {
    assert_eq!(
        retirement_time(1000, Duration::from_secs(3)).unwrap(),
        "1970-01-01T00:00:04Z"
    );
    assert!(matches!(
        retirement_time(-1, Duration::ZERO),
        Err(SandboxStoreError::InvalidTransaction(
            "retirement time precedes the epoch"
        ))
    ));
    assert!(matches!(
        retirement_time(i64::MAX, Duration::MAX),
        Err(SandboxStoreError::InvalidTransaction(
            "retirement timestamp overflow"
        ))
    ));
}

#[test]
fn retired_purge_time_keeps_the_original_receipt() {
    use cma_sandbox_ops::retirement_rules::{retired_purge_time, RetirementPublication};

    let stored = "2027-01-02T04:05:06.007Z";
    assert_eq!(
        retired_purge_time(RetirementPublication::Retired {
            purge_after: stored.into()
        }),
        Some(stored.into()),
    );
    for result in [
        RetirementPublication::Pending,
        RetirementPublication::StaleFence,
        RetirementPublication::Superseded,
    ] {
        assert_eq!(retired_purge_time(result), None);
    }
}

#[test]
fn outcomes_keep_the_original_receipt() {
    let receipt: cma_sandbox_domain::retirement_seal::RetirementReceipt = RetirementReceipt {
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        op_id: "retire".into(),
        op_fence: 7,
        accepted_at_ms: 10,
    };
    for outcome in [
        RetirementOutcome::Sealed(receipt.clone()),
        RetirementOutcome::Replayed(receipt.clone()),
        RetirementOutcome::Retired {
            receipt: receipt.clone(),
            purge_after: "2026-12-01T00:00:00Z".into(),
        },
    ] {
        let outcome: cma_sandbox_domain::retirement_seal::RetirementOutcome = outcome;
        assert_eq!(outcome.receipt(), &receipt);
    }
    assert_eq!(
        serde_json::to_value(&receipt).unwrap(),
        serde_json::json!({
            "sandbox_id": "sandbox",
            "owner": "owner",
            "op_id": "retire",
            "op_fence": 7,
            "accepted_at_ms": 10
        })
    );
}

#[test]
fn terminal_agent_keeps_sequence_and_fence() {
    let at = "2026-12-01T00:00:00Z";
    let mut current = super::skill_cases::fixture_agent();
    current.conversation.last_seq = 11;
    current.conversation.active_turn = Some(7);
    current.work.next_fence = 9;
    current.hydrate_operation_fence(11);
    current.revision = 20;
    let (terminal, logs) = terminal_agent(&current, at).unwrap();
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert_eq!(terminal.id, current.id);
    assert_eq!(terminal.owner, current.owner);
    assert_eq!(
        terminal.conversation.conversation_id,
        current.conversation.conversation_id
    );
    assert_eq!(terminal.conversation.active_turn, None);
    assert_eq!(terminal.conversation.last_seq, 14);
    assert_eq!(terminal.operation_fence(), 12);
    assert_eq!(terminal.work.next_fence, 10);
    assert_eq!(terminal.revision, 21);
    assert_eq!(
        logs.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![12, 13, 14]
    );
    assert!(matches!(
        logs[0].kind,
        AgentLogKind::TurnInterrupted { turn_sequence: 7 }
    ));
    assert!(matches!(
        logs[1].kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Deleted
        }
    ));
    assert!(matches!(logs[2].kind, AgentLogKind::Deleted));
    assert!(matches!(
        terminal_agent(&terminal, at),
        Err(SandboxStoreError::Conflict)
    ));

    current.conversation.last_seq = u64::MAX;
    assert!(matches!(
        terminal_agent(&current, at),
        Err(SandboxStoreError::SequenceConflict)
    ));
    current.conversation.last_seq = 11;
    current.work.next_fence = u64::MAX;
    assert!(matches!(
        terminal_agent(&current, at),
        Err(SandboxStoreError::Conflict)
    ));
}
