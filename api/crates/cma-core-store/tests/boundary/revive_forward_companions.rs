use cma_core_store::retained_provider_readback::revive_forward_companions::{
    forward_revive_agent_writer, forward_revive_command, forward_revive_owner_closure,
    ForwardReviveAgentWriter, ForwardReviveCommand, ForwardReviveOwnerClosure,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn forward_command_settlement_preserves_status_and_failure() {
    let at = "2027-01-02T10:00:00Z";
    let settle = |status| forward_revive_command(status, at, "agent_unavailable", "conflict");
    assert_eq!(settle(AgentStatus::Ready), ForwardReviveCommand::Runnable);
    assert_eq!(
        settle(AgentStatus::Failed),
        ForwardReviveCommand::Failed { code: "agent_unavailable", at },
    );
    for status in [
        AgentStatus::Starting,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Deleted,
    ] {
        assert_eq!(settle(status), ForwardReviveCommand::Refused("conflict"));
    }
}

#[test]
fn forward_agent_writer_keeps_attachment_and_format_order() {
    use ForwardReviveAgentWriter::{Legacy, Segmented};

    for (status, attachment) in [(AgentStatus::Ready, false), (AgentStatus::Failed, true)] {
        let result = forward_revive_agent_writer(
            status,
            attachment,
            || -> Result<Option<u8>, &str> { panic!("attachment refusal comes before row decoding") },
            "conflict",
        );
        assert_eq!(result, Err("conflict"));
    }
    for (status, attachment) in [(AgentStatus::Ready, true), (AgentStatus::Failed, false)] {
        for (format, expected) in [
            (Ok(Some(3)), Ok(Segmented)),
            (Ok(None), Ok(Legacy)),
            (Err("corrupt format"), Err("corrupt format")),
        ] {
            let mut reads = 0;
            let result = forward_revive_agent_writer(
                status,
                attachment,
                || {
                    reads += 1;
                    format
                },
                "conflict",
            );
            assert_eq!(result, expected);
            assert_eq!(reads, 1);
        }
    }
}

#[test]
fn only_applied_forward_publication_carries_complete_owner_evidence() {
    use ForwardReviveOwnerClosure::{Return, WithClosure, WithoutClosure};

    let slots = ["original-slot"];
    let predecessor = ("pause", 3);
    let proof = "original-proof";
    for published in [Confirmed::Replayed(()), Confirmed::StaleFence, Confirmed::Superseded] {
        assert_eq!(
            forward_revive_owner_closure(published, Some(slots), Some(predecessor), Some(proof)),
            Return(published),
        );
    }
    assert_eq!(
        forward_revive_owner_closure(Confirmed::Applied(()), Some(slots), Some(predecessor), Some(proof)),
        WithClosure { slots, predecessor, pause_proof: proof },
    );
    for (slots, predecessor, proof) in [
        (None, Some(predecessor), Some(proof)),
        (Some(slots), None, Some(proof)),
        (Some(slots), Some(predecessor), None),
    ] {
        assert_eq!(
            forward_revive_owner_closure(Confirmed::Applied(()), slots, predecessor, proof),
            WithoutClosure,
        );
    }
}

#[test]
fn forward_companions_keep_exact_rows_and_write_order() {
    use cma_core_store::retained_provider_readback::revive_forward_companions::{
        ForwardReviveCompanion::*, forward_revive_post_write,
    };
    let legacy = vec![("legacy-2", 8), ("legacy-1", 6)];
    let tombstones = [("home/path", 3), ("home/path", 4)];
    let events = vec!["revived", "agent-ready", "agent-failed"];
    for credential in [None, Some(("retained", 5))] {
        let mut expected = vec![
            PublishLegacy(legacy.clone()),
            ClearTombstones(&tombstones),
            SettleCommands,
            RecordUsage,
            AppendEvents(events.clone()),
        ];
        if let Some(authority) = credential {
            expected.insert(0, VerifyCredential(authority));
        }
        assert_eq!(
            forward_revive_post_write(credential, legacy.clone(), &tombstones, events.clone()),
            expected,
        );
    }
}

#[test]
fn forward_miss_checks_the_fence_before_replay() {
    use cma_core_store::retained_provider_readback::revive_forward_companions::{
        forward_revive_read, ForwardReviveFence, ForwardReviveRead as Seen,
        ForwardReviveReadNext as Next,
    };

    assert_eq!(forward_revive_read(Seen::Phase(Some(3))), Next::Current(3));
    assert_eq!(forward_revive_read::<u8>(Seen::Phase(None)), Next::CheckFence);
    assert_eq!(forward_revive_read::<u8>(Seen::MissFence(ForwardReviveFence::Current)), Next::ReadReplay);
    assert_eq!(forward_revive_read::<u8>(Seen::MissFence(ForwardReviveFence::Stale)), Next::Return(Confirmed::StaleFence));
    assert_eq!(forward_revive_read::<u8>(Seen::MissFence(ForwardReviveFence::Superseded)), Next::Return(Confirmed::Superseded));
    assert_eq!(forward_revive_read::<u8>(Seen::Replay(true)), Next::Return(Confirmed::Replayed(())));
    assert_eq!(forward_revive_read::<u8>(Seen::Replay(false)), Next::Return(Confirmed::Superseded));
}
