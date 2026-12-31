use cma_core_store::agent_log_segments::writer_control::rules::*;
use cma_core_store::agent_log_storage::publication_admission::rules::GateName;
use vstd::prelude::*;

verus! {

pub fn only_the_exact_flags_are_gate_commands() {
    proof {
        reveal_strlit("--agent-log-gate-status");
        reveal_strlit("--agent-log-gate-replace");
        reveal_strlit("--agent-log-gate-close");
        reveal_strlit("--agent-log-gate");
    }
    let status = gate_flag("--agent-log-gate-status");
    let replace = gate_flag("--agent-log-gate-replace");
    let close = gate_flag("--agent-log-gate-close");
    let other = gate_flag("--agent-log-gate");
    assert(status == Some(GateFlag::Status) && replace == Some(GateFlag::Replace) && close == Some(GateFlag::Close) && other is None); // checks gate_command_flag_rule with gate_command_client::only_the_exact_flags_are_gate_commands in agent_log_gate_command::a_gate_command_is_exact
}

pub fn each_command_has_its_own_number_of_arguments(gate: &str, revision: &str, path: &str) {
    proof {
        reveal_strlit("--agent-log-gate-status");
        reveal_strlit("--agent-log-gate-replace");
        reveal_strlit("--agent-log-gate-close");
    }
    let status = gate_request(&["--agent-log-gate-status", gate]);
    let close = gate_request(&["--agent-log-gate-close", gate, revision]);
    let replace = gate_request(&["--agent-log-gate-replace", gate, revision, path]);
    let short = gate_request(&["--agent-log-gate-replace", gate, revision]);
    let long = gate_request(&["--agent-log-gate-status", gate, revision]);
    let bare = gate_request(&["--agent-log-gate-close"]);
    let ghost own = status == (GateRequest::Status { gate }) && close == (GateRequest::Close { gate, revision })
        && replace == (GateRequest::Replace { gate, revision, path });
    assert(own && short is Usage && long is Usage && bare is Usage); // checks gate_command_request_rule with gate_command_client::each_command_has_its_own_number_of_arguments in agent_log_gate_command::a_gate_command_is_exact
}

pub fn only_the_two_gates_have_names() {
    proof {
        reveal_strlit("agent_log_segments_v1");
        reveal_strlit("agent_log_capacity_recovery_v1");
        reveal_strlit("agent_log_segments");
    }
    let segments = gate_name("agent_log_segments_v1");
    let recovery = gate_name("agent_log_capacity_recovery_v1");
    let other = gate_name("agent_log_segments");
    assert(segments == Some(GateName::Segments) && recovery == Some(GateName::CapacityRecovery) && other is None); // checks gate_command_name_rule with gate_command_client::only_the_two_gates_have_names in agent_log_gate_command::a_gate_command_is_exact
}

pub fn a_revision_is_canonical_and_has_a_successor() {
    proof {
        reveal_strlit("1");
        reveal_strlit("01");
    }
    let own = gate_revision(1, "1", "1");
    let padded = gate_revision(1, "01", "1");
    let negative = gate_revision(-1, "1", "1");
    let last = gate_revision(i64::MAX, "1", "1");
    assert(own == Some(1i64) && padded is None && negative is None && last is None); // checks gate_command_revision_rule with gate_command_client::a_revision_is_canonical_and_has_a_successor in agent_log_gate_command::a_gate_command_is_exact
}

}
