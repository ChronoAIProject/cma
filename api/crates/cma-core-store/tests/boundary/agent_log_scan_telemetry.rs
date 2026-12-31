use cma_core_store::agent_log_storage::scan_telemetry::{caller::CALLERS, rules::*, ScanCaller};
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[test]
fn only_a_command_proof_reads_its_whole_log_in_one_batch() {
    for caller in CALLERS {
        let whole = caller == ScanCaller::CommandReconciliation;
        assert_eq!(scan_batch(caller, 9), whole.then_some(9), "{caller:?}");
    }
}

#[test]
fn a_scan_is_paused_timed_and_named_by_its_rules() {
    const BUDGET: u128 = 2_000_000;
    assert!(yield_due(true, Some(BUDGET), BUDGET) && !yield_due(true, Some(BUDGET - 1), BUDGET));
    assert!(!yield_due(false, Some(u128::MAX), BUDGET) && !yield_due(true, None, 0));

    assert_eq!(CLOCK_STRIDE, 8);
    let mut counted = 0;
    let steps: Vec<_> = (0..16)
        .map(|_| match checkpoint_step(true, counted) {
            CheckpointStep::Count(next) => {
                counted = next;
                false
            }
            CheckpointStep::ReadClock => {
                counted = 0;
                true
            }
            CheckpointStep::Skip => panic!("an enabled budget is never skipped"),
        })
        .collect();
    let reads: Vec<_> = (0..16).filter(|step| steps[*step]).collect();
    assert_eq!(reads, [7, 15]);
    assert_eq!(checkpoint_step(false, 7), CheckpointStep::Skip);

    assert!(replaces_longest(3, 4) && !replaces_longest(4, 4) && !replaces_longest(4, 3));
    for measured in [false, true] {
        assert_eq!(poll_step(true, measured), PollStep::Suspend);
    }
    assert_eq!(poll_step(false, true), PollStep::Measure);
    assert_eq!(poll_step(false, false), PollStep::Keep);

    for success in [false, true] {
        let label = outcome_label(success);
        let expected = if success { "success" } else { "failed" };
        assert_eq!((label.index, label.name), (usize::from(success), expected));
        assert_eq!(due_report(true, success), Some(label));
        assert_eq!(due_report(false, success), None);
    }
    assert_eq!(saturated_total(3, 4), 7);
    assert_eq!(saturated_total(u64::MAX - 1, 1), u64::MAX);
    assert_eq!(saturated_total(u64::MAX - 1, 9), u64::MAX);
}

#[test]
fn every_caller_is_seen_as_its_own_kind() {
    const NONE: &str = "not_applicable";
    let expected = [
        (
            "WorkerPublication(Start)",
            "worker_publication",
            "start_agent",
        ),
        ("WorkerPublication(Turn)", "worker_publication", "turn"),
        (
            "WorkerPublication(Stop)",
            "worker_publication",
            "stop_agent",
        ),
        (
            "WorkerPublication(Restart)",
            "worker_publication",
            "restart_agent",
        ),
        (
            "WorkerPublication(Delete)",
            "worker_publication",
            "delete_agent",
        ),
        (
            "CapacitySettlement(Start)",
            "capacity_settlement",
            "start_agent",
        ),
        ("CapacitySettlement(Turn)", "capacity_settlement", "turn"),
        (
            "CapacitySettlement(Stop)",
            "capacity_settlement",
            "stop_agent",
        ),
        (
            "CapacitySettlement(Restart)",
            "capacity_settlement",
            "restart_agent",
        ),
        (
            "CapacitySettlement(Delete)",
            "capacity_settlement",
            "delete_agent",
        ),
        ("RuntimeReconciliation", "runtime_reconciliation", NONE),
        ("RecoveryProof", "recovery_proof", NONE),
        ("InactivityProof", "inactivity_proof", NONE),
        ("TitleDiscovery", "title_discovery", NONE),
        ("PublicWindowPrefix", "public_window_prefix", NONE),
        ("ConversationPublication", "conversation_publication", NONE),
        ("Checkpoint", "checkpoint", NONE),
        ("CommandAdmission", "command_admission", NONE),
        ("UnknownCommitProof", "unknown_commit_proof", NONE),
        ("Other", "other", NONE),
        ("CommandReconciliation", "command_reconciliation", NONE),
    ];
    assert_eq!(CALLERS.len(), expected.len());
    for (index, (caller, (kind, name, step))) in CALLERS.into_iter().zip(expected).enumerate() {
        assert_eq!(format!("{:?}", caller_kind(caller).unwrap()), kind);
        // The view keeps the caller's own name, so no two callers can share a kind.
        assert_eq!(format!("{caller:?}").replace("Agent)", ")"), kind);
        assert_eq!(
            (caller.index(), caller.name(), caller.worker_step()),
            (index, name, step)
        );
    }
}

#[test]
fn only_the_five_agent_operations_have_a_history() {
    let agent = [
        (MajorOpKind::StartAgent, AgentOperation::Start),
        (MajorOpKind::Turn, AgentOperation::Turn),
        (MajorOpKind::StopAgent, AgentOperation::Stop),
        (MajorOpKind::RestartAgent, AgentOperation::Restart),
        (MajorOpKind::DeleteAgent, AgentOperation::Delete),
    ];
    for (kind, operation) in agent {
        assert_eq!(agent_operation(kind), Some(operation));
    }
    for kind in [
        MajorOpKind::ClaimPreparedSandbox,
        MajorOpKind::ProvisionSandbox,
        MajorOpKind::CreateWorkspace,
        MajorOpKind::RemoveWorkspace,
        MajorOpKind::PauseSandbox,
        MajorOpKind::ReviveSandbox,
        MajorOpKind::UpdateSandboxImage,
        MajorOpKind::RetireSandbox,
    ] {
        assert_eq!(agent_operation(kind), None, "{kind:?}");
        assert_eq!(caller_kind(ScanCaller::WorkerPublication(kind)), None);
        assert_eq!(caller_kind(ScanCaller::CapacitySettlement(kind)), None);
    }
}

#[test]
#[should_panic(expected = "only Agent operations publish Agent history")]
fn an_operation_without_agent_history_has_no_label() {
    ScanCaller::WorkerPublication(MajorOpKind::PauseSandbox).name();
}
