use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn scan_yield_due_rule(enabled: bool, elapsed: Option<u128>, budget: u128, due: bool) -> bool {
    due == (enabled && elapsed is Some && elapsed->0 >= budget)
}

pub open spec fn scan_checkpoint_rule(enabled: bool, counted: u8, step: CheckpointStep) -> bool {
    step == if !enabled {
        CheckpointStep::Skip
    } else if counted < 7 {
        CheckpointStep::Count((counted + 1) as u8)
    } else {
        CheckpointStep::ReadClock
    }
}

pub open spec fn scan_longest_rule(longest: u128, measured: u128, replaces: bool) -> bool {
    replaces == (longest < measured)
}

pub open spec fn scan_poll_rule(pending: bool, measured: bool, step: PollStep) -> bool {
    &&& step is Suspend == pending
    &&& step is Measure == (!pending && measured)
}

pub open spec fn scan_agent_operation_rule(kind: MajorOpKind, operation: Option<AgentOperation>) -> bool {
    match operation {
        Some(AgentOperation::Start) => kind is StartAgent,
        Some(AgentOperation::Turn) => kind is Turn,
        Some(AgentOperation::Stop) => kind is StopAgent,
        Some(AgentOperation::Restart) => kind is RestartAgent,
        Some(AgentOperation::Delete) => kind is DeleteAgent,
        None => !(kind is StartAgent || kind is Turn || kind is StopAgent || kind is RestartAgent || kind is DeleteAgent),
    }
}

pub open spec fn scan_batch_rule(caller: ScanCaller, complete: u32, batch: Option<u32>) -> bool {
    batch == if caller is CommandReconciliation { Some(complete) } else { None }
}

pub open spec fn scan_caller_kind_rule(caller: ScanCaller, kind: Option<CallerKind>) -> bool {
    match caller {
        ScanCaller::WorkerPublication(operation) => match kind {
            Some(CallerKind::WorkerPublication(agent)) => scan_agent_operation_rule(operation, Some(agent)),
            Some(_) => false,
            None => scan_agent_operation_rule(operation, None),
        },
        ScanCaller::CapacitySettlement(operation) => match kind {
            Some(CallerKind::CapacitySettlement(agent)) => scan_agent_operation_rule(operation, Some(agent)),
            Some(_) => false,
            None => scan_agent_operation_rule(operation, None),
        },
        ScanCaller::RuntimeReconciliation => kind == Some(CallerKind::RuntimeReconciliation),
        ScanCaller::RecoveryProof => kind == Some(CallerKind::RecoveryProof),
        ScanCaller::InactivityProof => kind == Some(CallerKind::InactivityProof),
        ScanCaller::TitleDiscovery => kind == Some(CallerKind::TitleDiscovery),
        ScanCaller::PublicWindowPrefix => kind == Some(CallerKind::PublicWindowPrefix),
        ScanCaller::ConversationPublication => kind == Some(CallerKind::ConversationPublication),
        ScanCaller::Checkpoint => kind == Some(CallerKind::Checkpoint),
        ScanCaller::CommandAdmission => kind == Some(CallerKind::CommandAdmission),
        ScanCaller::CommandReconciliation => kind == Some(CallerKind::CommandReconciliation),
        ScanCaller::UnknownCommitProof => kind == Some(CallerKind::UnknownCommitProof),
        ScanCaller::Other => kind == Some(CallerKind::Other),
    }
}

pub open spec fn scan_operation_label_rule(operation: AgentOperation, label: OperationLabel) -> bool {
    match operation {
        AgentOperation::Start => label.index == 0 && label.step@ == "start_agent"@,
        AgentOperation::Turn => label.index == 1 && label.step@ == "turn"@,
        AgentOperation::Stop => label.index == 2 && label.step@ == "stop_agent"@,
        AgentOperation::Restart => label.index == 3 && label.step@ == "restart_agent"@,
        AgentOperation::Delete => label.index == 4 && label.step@ == "delete_agent"@,
    }
}

/// The place in the counters and the public name of one caller without an operation.
pub open spec fn scan_caller_name(caller: CallerKind) -> (int, Seq<char>) {
    match caller {
        CallerKind::WorkerPublication(_) => (0, "worker_publication"@),
        CallerKind::CapacitySettlement(_) => (5, "capacity_settlement"@),
        CallerKind::RuntimeReconciliation => (10, "runtime_reconciliation"@),
        CallerKind::RecoveryProof => (11, "recovery_proof"@),
        CallerKind::InactivityProof => (12, "inactivity_proof"@),
        CallerKind::TitleDiscovery => (13, "title_discovery"@),
        CallerKind::PublicWindowPrefix => (14, "public_window_prefix"@),
        CallerKind::ConversationPublication => (15, "conversation_publication"@),
        CallerKind::Checkpoint => (16, "checkpoint"@),
        CallerKind::CommandAdmission => (17, "command_admission"@),
        CallerKind::UnknownCommitProof => (18, "unknown_commit_proof"@),
        CallerKind::Other => (19, "other"@),
        CallerKind::CommandReconciliation => (20, "command_reconciliation"@),
    }
}

pub open spec fn scan_caller_label_rule(caller: CallerKind, label: CallerLabel) -> bool {
    let (place, name) = scan_caller_name(caller);
    &&& label.name@ == name
    &&& match caller {
        CallerKind::WorkerPublication(operation) | CallerKind::CapacitySettlement(operation) => {
            scan_operation_label_rule(operation, OperationLabel { index: (label.index - place) as usize, step: label.step })
                && place <= label.index < place + 5
        },
        _ => label.index == place && label.step@ == "not_applicable"@,
    }
}

pub open spec fn scan_outcome_rule(success: bool, label: OutcomeLabel) -> bool {
    if success { label.index == 1 && label.name@ == "success"@ } else { label.index == 0 && label.name@ == "failed"@ }
}

pub open spec fn scan_report_rule(changed: bool, success: bool, report: Option<OutcomeLabel>) -> bool {
    match report {
        Some(label) => changed && scan_outcome_rule(success, label),
        None => !changed,
    }
}

pub open spec fn scan_total_rule(total: u64, delta: u64, sum: u64) -> bool {
    sum == if total + delta > u64::MAX { u64::MAX as int } else { total + delta }
}

pub open spec fn scan_micros_rule(elapsed: u128, counted: u64) -> bool {
    counted as int == if elapsed <= 0xffff_ffff_ffff_ffff { elapsed as int } else { 0xffff_ffff_ffff_ffff }
}

}
