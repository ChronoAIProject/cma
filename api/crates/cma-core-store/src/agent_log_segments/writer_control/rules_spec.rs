verus! {

pub open spec fn gate_command_flag_rule(argument: &str, flag: Option<GateFlag>) -> bool {
    match flag {
        Some(GateFlag::Status) => argument@ == "--agent-log-gate-status"@,
        Some(GateFlag::Replace) => argument@ == "--agent-log-gate-replace"@,
        Some(GateFlag::Close) => argument@ == "--agent-log-gate-close"@,
        None => argument@ != "--agent-log-gate-status"@ && argument@ != "--agent-log-gate-replace"@
            && argument@ != "--agent-log-gate-close"@,
    }
}

pub open spec fn gate_command_form(arguments: Seq<&str>, flag: Seq<char>, number: nat) -> bool {
    arguments.len() == number && arguments[0]@ == flag
}

pub open spec fn gate_command_request_rule(arguments: Seq<&str>, request: GateRequest) -> bool {
    match request {
        GateRequest::Status { gate } => gate_command_form(arguments, "--agent-log-gate-status"@, 2) && gate == arguments[1],
        GateRequest::Close { gate, revision } => gate_command_form(arguments, "--agent-log-gate-close"@, 3)
            && gate == arguments[1] && revision == arguments[2],
        GateRequest::Replace { gate, revision, path } => gate_command_form(arguments, "--agent-log-gate-replace"@, 4)
            && gate == arguments[1] && revision == arguments[2] && path == arguments[3],
        GateRequest::Usage => !gate_command_form(arguments, "--agent-log-gate-status"@, 2)
            && !gate_command_form(arguments, "--agent-log-gate-close"@, 3)
            && !gate_command_form(arguments, "--agent-log-gate-replace"@, 4),
    }
}

pub open spec fn gate_command_name_rule(argument: &str, name: Option<GateName>) -> bool {
    match name {
        Some(GateName::Segments) => argument@ == "agent_log_segments_v1"@,
        Some(GateName::CapacityRecovery) => argument@ == "agent_log_capacity_recovery_v1"@,
        None => argument@ != "agent_log_segments_v1"@ && argument@ != "agent_log_capacity_recovery_v1"@,
    }
}

pub open spec fn gate_command_revision_rule(
    revision: i64, text: &str, canonical: &str, accepted: Option<i64>,
) -> bool {
    accepted == if 0 <= revision < i64::MAX && text@ == canonical@ { Some(revision) } else { None }
}

}
