//! JSON exchanges on the supervisor's dedicated ownership and recovery paths.
use super::assert_json;
use crate::owner_protocol::*;
use crate::wire::v4::RuntimeIdentity;

#[test]
fn agent_ownership() {
    let owner = TransportOwner {
        protocol: 1,
        agent_id: "agent-1".into(),
        instance_id: "member".into(),
        epoch: 7,
    };
    assert_json(
        owner.clone(),
        r#"{"protocol":1,"agent_id":"agent-1","instance_id":"member","epoch":7}"#,
    );
    assert_json(
        OwnerChallenge {
            protocol: 1,
            nonce: "sample".into(),
            valid_for_ms: 10000,
        },
        r#"{"protocol":1,"nonce":"sample","valid_for_ms":10000}"#,
    );
    assert_json(
        OwnerConfirmation {
            owner: owner.clone(),
            nonce: "sample".into(),
        },
        r#"{"owner":{"protocol":1,"agent_id":"agent-1","instance_id":"member","epoch":7},"nonce":"sample"}"#,
    );
    assert_json(
        OwnerAcknowledgement { owner, protocol: 1 },
        r#"{"owner":{"protocol":1,"agent_id":"agent-1","instance_id":"member","epoch":7},"protocol":1}"#,
    );
}

#[test]
fn sandbox_ownership() {
    let receiver = RuntimeIdentity {
        sandbox_id: "sandbox".into(),
        generation: 2,
        home_identity: "home".into(),
        boot_id: "boot".into(),
    };
    let owner = SandboxTransportOwner {
        protocol: 1,
        runtime: receiver.clone(),
        instance_id: "member".into(),
        epoch: 7,
    };
    assert_json(
        receiver.clone(),
        r#"{"sandbox_id":"sandbox","generation":2,"home_identity":"home","boot_id":"boot"}"#,
    );
    assert_json(
        owner.clone(),
        concat!(
            r#"{"protocol":1,"runtime":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","#,
            r#""boot_id":"boot"},"instance_id":"member","epoch":7}"#,
        ),
    );
    assert_json(
        SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "sample".into(),
            valid_for_ms: 1000,
        },
        concat!(
            r#"{"owner":{"protocol":1,"runtime":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","#,
            r#""boot_id":"boot"},"instance_id":"member","epoch":7},"nonce":"sample","valid_for_ms":1000}"#,
        ),
    );
    assert_json(
        SandboxOwnerConfirmation {
            owner: owner.clone(),
            nonce: "sample".into(),
        },
        concat!(
            r#"{"owner":{"protocol":1,"runtime":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","#,
            r#""boot_id":"boot"},"instance_id":"member","epoch":7},"nonce":"sample"}"#,
        ),
    );
    assert_json(
        SandboxOwnerAcknowledgement {
            owner: owner.clone(),
        },
        concat!(
            r#"{"owner":{"protocol":1,"runtime":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","#,
            r#""boot_id":"boot"},"instance_id":"member","epoch":7}}"#,
        ),
    );
    assert_json(
        SandboxOwnerWatermark {
            receiver,
            record: SandboxOwnerRecord::Present {
                owner,
                retired: false,
            },
        },
        concat!(
            r#"{"receiver":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","boot_id":"boot"},"#,
            r#""record":{"state":"present","owner":{"protocol":1,"runtime":{"sandbox_id":"sandbox","generation":2,"#,
            r#""home_identity":"home","boot_id":"boot"},"instance_id":"member","epoch":7},"retired":false}}"#,
        ),
    );
}

#[test]
fn desktop_ownership() {
    use crate::desktop_ownership::wire::{
        DesktopAcknowledgement, DesktopChallengeRequest, DesktopConfirmation,
    };
    use crate::{DesktopOwnership, DesktopOwnershipChallenge};

    // The redacted desktop messages do not all implement Debug and Eq.
    #[track_caller]
    fn check<T: serde::Serialize + serde::de::DeserializeOwned>(value: T, literal: &str) {
        assert_eq!(serde_json::to_string(&value).unwrap(), literal);
        let decoded = serde_json::from_str::<T>(literal).unwrap();
        assert_eq!(serde_json::to_string(&decoded).unwrap(), literal);
    }

    let ownership = DesktopOwnership {
        sandbox_id: "sandbox".into(),
        session_id: "viewer".into(),
        runtime_id: "runtime".into(),
        boot_id: Some("boot".into()),
        epoch: 7,
        issued_at_ms: 10,
        expires_at_ms: 20,
    };
    check(
        DesktopChallengeRequest {
            sandbox_id: "sandbox".into(),
            runtime_id: "runtime".into(),
            previous: None,
        },
        r#"{"sandbox_id":"sandbox","runtime_id":"runtime","previous":null}"#,
    );
    check(
        DesktopOwnershipChallenge {
            nonce: "sample".into(),
            valid_for_ms: 10000,
        },
        r#"{"nonce":"sample","valid_for_ms":10000}"#,
    );
    check(
        DesktopConfirmation {
            ownership: ownership.clone(),
            nonce: "sample".into(),
        },
        concat!(
            r#"{"ownership":{"sandbox_id":"sandbox","session_id":"viewer","runtime_id":"runtime","boot_id":"boot","#,
            r#""epoch":7,"issued_at_ms":10,"expires_at_ms":20},"nonce":"sample"}"#,
        ),
    );
    check(
        DesktopAcknowledgement {
            ownership: ownership.clone(),
        },
        concat!(
            r#"{"ownership":{"sandbox_id":"sandbox","session_id":"viewer","runtime_id":"runtime","boot_id":"boot","#,
            r#""epoch":7,"issued_at_ms":10,"expires_at_ms":20}}"#,
        ),
    );
    check(
        ownership,
        concat!(
            r#"{"sandbox_id":"sandbox","session_id":"viewer","runtime_id":"runtime","boot_id":"boot","#,
            r#""epoch":7,"issued_at_ms":10,"expires_at_ms":20}"#,
        ),
    );
}

#[test]
fn capacity_recovery() {
    use crate::agent_capacity_recovery::*;

    let request = CapacityRecoveryRequest {
        operation_key: "op".into(),
        target: RetainedAgentTarget {
            sandbox_id: "sandbox".into(),
            agent_id: "agent-1".into(),
            runtime: crate::RuntimeHandle::new("runtime"),
            boot_id: "boot".into(),
            provision_generation: 2,
            home_identity: "home".into(),
            conversation_id: "chat".into(),
            conversation_generation: 3,
            original_open_operation: "open".into(),
            original_open_sha256: "digest".into(),
            active_turn: Some(4),
        },
        writer_fence: 7,
        challenge: "sample".into(),
    };
    assert_json(
        request.clone(),
        concat!(
            r#"{"operation_key":"op","target":{"sandbox_id":"sandbox","agent_id":"agent-1","runtime":"runtime","#,
            r#""boot_id":"boot","provision_generation":2,"home_identity":"home","conversation_id":"chat","#,
            r#""conversation_generation":3,"original_open_operation":"open","original_open_sha256":"digest","#,
            r#""active_turn":4},"writer_fence":7,"challenge":"sample"}"#,
        ),
    );
    assert_json(
        CapacityRecoveryNativeProof {
            confirmation: CapacityRecoveryConfirmation {
                request,
                native_state: ConfirmedAgentState::WaitingApproval {
                    prompt_id: "prompt".into(),
                    approval_id: "approval".into(),
                },
                output: RetainedOutputBoundary {
                    stream_id: "stream".into(),
                    acknowledged_through: 5,
                    first_retained: 6,
                    observed_through: 8,
                },
            },
            cwd: "/fixture/branch".into(),
        },
        concat!(
            r#"{"confirmation":{"request":{"operation_key":"op","target":{"sandbox_id":"sandbox","agent_id":"agent-1","#,
            r#""runtime":"runtime","boot_id":"boot","provision_generation":2,"home_identity":"home","conversation_id":"chat","#,
            r#""conversation_generation":3,"original_open_operation":"open","original_open_sha256":"digest","#,
            r#""active_turn":4},"writer_fence":7,"challenge":"sample"},"#,
            r#""native_state":{"state":"waiting_approval","prompt_id":"prompt","approval_id":"approval"},"#,
            r#""output":{"stream_id":"stream","acknowledged_through":5,"first_retained":6,"observed_through":8}},"#,
            r#""cwd":"/fixture/branch"}"#,
        ),
    );
}
