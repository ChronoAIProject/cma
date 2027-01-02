use cma_core_store::agent_log_storage::scan_telemetry::rules::*;
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn only_an_enabled_budget_is_due_at_its_limit() {
    let early = yield_due(true, Some(1_999_999), 2_000_000);
    let due = yield_due(true, Some(2_000_000), 2_000_000);
    let disabled = yield_due(false, Some(u128::MAX), 2_000_000);
    let waiting = yield_due(true, None, 0);
    assert(!early && due && !disabled && !waiting); // checks scan_yield_due_rule with scan_telemetry_client::only_an_enabled_budget_is_due_at_its_limit in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn the_clock_is_read_at_every_eighth_checkpoint() {
    let first = checkpoint_step(true, 0);
    let seventh = checkpoint_step(true, 6);
    let eighth = checkpoint_step(true, 7);
    let disabled = checkpoint_step(false, 7);
    assert(first == CheckpointStep::Count(1) && seventh == CheckpointStep::Count(7) && eighth is ReadClock && disabled is Skip); // checks scan_checkpoint_rule with scan_telemetry_client::the_clock_is_read_at_every_eighth_checkpoint in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn only_a_longer_time_replaces_the_longest() {
    let longer = replaces_longest(3, 4);
    let equal = replaces_longest(4, 4);
    let shorter = replaces_longest(4, 3);
    assert(longer && !equal && !shorter); // checks scan_longest_rule with scan_telemetry_client::only_a_longer_time_replaces_the_longest in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn waiting_ends_a_section_and_is_never_measured() {
    let waiting = poll_step(true, true);
    let measured = poll_step(false, true);
    let kept = poll_step(false, false);
    assert(waiting is Suspend && measured is Measure && kept is Keep); // checks scan_poll_rule with scan_telemetry_client::waiting_ends_a_section_and_is_never_measured in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn only_agent_operations_have_a_history() {
    let start = agent_operation(MajorOpKind::StartAgent);
    let turn = agent_operation(MajorOpKind::Turn);
    let stop = agent_operation(MajorOpKind::StopAgent);
    let restart = agent_operation(MajorOpKind::RestartAgent);
    let delete = agent_operation(MajorOpKind::DeleteAgent);
    let pause = agent_operation(MajorOpKind::PauseSandbox);
    let retire = agent_operation(MajorOpKind::RetireSandbox);
    assert(start == Some(AgentOperation::Start) && turn == Some(AgentOperation::Turn) && stop == Some(AgentOperation::Stop) && restart == Some(AgentOperation::Restart) && delete == Some(AgentOperation::Delete) && pause is None && retire is None); // checks scan_agent_operation_rule with scan_telemetry_client::only_agent_operations_have_a_history in agent_log_scan_telemetry::every_caller_is_seen_as_its_own_kind
}

pub fn a_caller_keeps_its_own_kind() {
    let published = caller_kind(ScanCaller::WorkerPublication(MajorOpKind::Turn));
    let settled = caller_kind(ScanCaller::CapacitySettlement(MajorOpKind::Turn));
    let refused = caller_kind(ScanCaller::WorkerPublication(MajorOpKind::PauseSandbox));
    let unsettled = caller_kind(ScanCaller::CapacitySettlement(MajorOpKind::RetireSandbox));
    let recovery = caller_kind(ScanCaller::RecoveryProof);
    let inactivity = caller_kind(ScanCaller::InactivityProof);
    let other = caller_kind(ScanCaller::Other);
    assert(published == Some(CallerKind::WorkerPublication(AgentOperation::Turn)) && settled == Some(CallerKind::CapacitySettlement(AgentOperation::Turn)) && refused is None && unsettled is None && recovery == Some(CallerKind::RecoveryProof) && inactivity == Some(CallerKind::InactivityProof) && other == Some(CallerKind::Other)); // checks scan_caller_kind_rule with scan_telemetry_client::a_caller_keeps_its_own_kind in agent_log_scan_telemetry::every_caller_is_seen_as_its_own_kind
}

pub fn each_operation_has_its_own_step() {
    let start = operation_label(AgentOperation::Start);
    let turn = operation_label(AgentOperation::Turn);
    let stop = operation_label(AgentOperation::Stop);
    let restart = operation_label(AgentOperation::Restart);
    let delete = operation_label(AgentOperation::Delete);
    assert(start.index == 0 && start.step@ == "start_agent"@ && turn.index == 1 && turn.step@ == "turn"@ && stop.index == 2 && stop.step@ == "stop_agent"@ && restart.index == 3 && restart.step@ == "restart_agent"@ && delete.index == 4 && delete.step@ == "delete_agent"@); // checks scan_operation_label_rule with scan_telemetry_client::each_operation_has_its_own_step in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn a_settlement_never_shares_a_counter_with_a_publication() {
    let published = caller_label(CallerKind::WorkerPublication(AgentOperation::Delete));
    let settled = caller_label(CallerKind::CapacitySettlement(AgentOperation::Start));
    let runtime = caller_label(CallerKind::RuntimeReconciliation);
    let last = caller_label(CallerKind::CommandReconciliation);
    assert(published.index == 4 && published.name@ == "worker_publication"@ && settled.index == 5 && settled.name@ == "capacity_settlement"@ && settled.step@ == "start_agent"@ && runtime.index == 10 && runtime.step@ == "not_applicable"@ && last.index == 20 && last.name@ == "command_reconciliation"@); // checks scan_caller_label_rule with scan_telemetry_client::a_settlement_never_shares_a_counter_with_a_publication in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn a_failed_scan_is_never_a_success() {
    let done = outcome_label(true);
    let failed = outcome_label(false);
    assert(done.index == 1 && done.name@ == "success"@ && failed.index == 0 && failed.name@ == "failed"@); // checks scan_outcome_rule with scan_telemetry_client::a_failed_scan_is_never_a_success in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn an_unchanged_counter_is_not_reported() {
    let done = due_report(true, true);
    let failed = due_report(true, false);
    let unchanged = due_report(false, true);
    assert(done is Some && done->0.name@ == "success"@ && failed is Some && failed->0.name@ == "failed"@ && unchanged is None); // checks scan_report_rule with scan_telemetry_client::an_unchanged_counter_is_not_reported in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

pub fn a_total_stays_at_its_largest_value() {
    let small = saturated_total(3, 4);
    let last = saturated_total(u64::MAX - 1, 1);
    let full = saturated_total(u64::MAX - 1, 9);
    assert(small == 7 && last == u64::MAX && full == u64::MAX); // checks scan_total_rule with scan_telemetry_client::a_total_stays_at_its_largest_value in agent_log_scan_telemetry::a_scan_is_paused_timed_and_named_by_its_rules
}

fn only_a_command_proof_reads_its_whole_log_in_one_batch() {
    let command = scan_batch(ScanCaller::CommandReconciliation, 9);
    let admission = scan_batch(ScanCaller::CommandAdmission, 9);
    let window = scan_batch(ScanCaller::PublicWindowPrefix, 9);
    assert(command == Some(9u32) && admission is None && window is None); // checks scan_batch_rule with scan_telemetry_client::only_a_command_proof_reads_its_whole_log_in_one_batch in agent_log_scan_telemetry::only_a_command_proof_reads_its_whole_log_in_one_batch
}

pub fn a_measured_time_stops_at_the_largest_counter() {
    let short = counted_micros(1_999_999);
    let last = counted_micros(0xffff_ffff_ffff_ffff);
    let over = counted_micros(0x1_0000_0000_0000_0000);
    assert(short == 1_999_999 && last == 0xffff_ffff_ffff_ffff && over == 0xffff_ffff_ffff_ffff); // checks scan_micros_rule with scan_telemetry_client::a_measured_time_stops_at_the_largest_counter in agent_log_scan_telemetry::a_measured_time_stops_at_the_largest_counter
}

}
