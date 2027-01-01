verus! {

pub open spec fn command_budget_error_rule(code: CommandFailureCode, result: Option<BudgetError>) -> bool {
    result == match code {
        CommandFailureCode::OwnerBudgetExhausted => Some(BudgetError::OwnerExhausted),
        CommandFailureCode::TurnBudgetExhausted => Some(BudgetError::TurnExhausted),
        CommandFailureCode::BudgetUnavailable => Some(BudgetError::Unavailable),
        CommandFailureCode::PlatformBudgetExhausted => Some(BudgetError::PlatformExhausted),
        _ => None,
    }
}

pub open spec fn command_from_budget_rule(reason: BudgetError, result: CommandFailureCode) -> bool {
    result == match reason {
        BudgetError::OwnerExhausted => CommandFailureCode::OwnerBudgetExhausted,
        BudgetError::TurnExhausted => CommandFailureCode::TurnBudgetExhausted,
        BudgetError::Unavailable | BudgetError::InvalidPolicy => CommandFailureCode::BudgetUnavailable,
        BudgetError::PlatformExhausted => CommandFailureCode::PlatformBudgetExhausted,
    }
}

pub open spec fn command_legacy_code_rule(code: CommandFailureCode, result: CommandFailureCode) -> bool {
    let legacy_exec = code is CredentialSetupRequired || code is ConnectionsRequired
        || code is OwnerBudgetExhausted || code is TurnBudgetExhausted || code is BudgetUnavailable
        || code is PlatformBudgetExhausted || code is SessionCapacityUnavailable;
    result == if legacy_exec { CommandFailureCode::ExecutionFailed } else { code }
}

pub open spec fn command_failure_wire_rule(code: CommandFailureCode, form: (u32, &str)) -> bool {
    match code {
        CommandFailureCode::QueueTimeout => form.0 == 0 && form.1@ == "queue_timeout"@,
        CommandFailureCode::SandboxReviveTimeout => form.0 == 1 && form.1@ == "sandbox_revive_timeout"@,
        CommandFailureCode::AuthorityRevoked => form.0 == 2 && form.1@ == "authority_revoked"@,
        CommandFailureCode::AuthorityUnavailable => form.0 == 3 && form.1@ == "authority_unavailable"@,
        CommandFailureCode::CredentialSetupRequired => form.0 == 4 && form.1@ == "credential_setup_required"@,
        CommandFailureCode::ConnectionsRequired => form.0 == 5 && form.1@ == "connections_required"@,
        CommandFailureCode::AgentUnavailable => form.0 == 6 && form.1@ == "agent_unavailable"@,
        CommandFailureCode::TargetTurnChanged => form.0 == 7 && form.1@ == "target_turn_changed"@,
        CommandFailureCode::RuntimeUnavailable => form.0 == 8 && form.1@ == "runtime_unavailable"@,
        CommandFailureCode::RuntimeLost => form.0 == 9 && form.1@ == "runtime_lost"@,
        CommandFailureCode::ExecutionFailed => form.0 == 10 && form.1@ == "execution_failed"@,
        CommandFailureCode::OwnerBudgetExhausted => form.0 == 11 && form.1@ == "owner_budget_exhausted"@,
        CommandFailureCode::TurnBudgetExhausted => form.0 == 12 && form.1@ == "turn_budget_exhausted"@,
        CommandFailureCode::BudgetUnavailable => form.0 == 13 && form.1@ == "budget_unavailable"@,
        CommandFailureCode::PlatformBudgetExhausted => form.0 == 14 && form.1@ == "platform_budget_exhausted"@,
        CommandFailureCode::SessionCapacityUnavailable => form.0 == 15 && form.1@ == "session_capacity_unavailable"@,
    }
}

pub open spec fn stored_command_failure_rule(ordinal: u32, code: Option<CommandFailureCode>) -> bool {
    code == match ordinal {
        0 => Some(CommandFailureCode::QueueTimeout),
        1 => Some(CommandFailureCode::SandboxReviveTimeout),
        2 => Some(CommandFailureCode::AuthorityRevoked),
        3 => Some(CommandFailureCode::AuthorityUnavailable),
        4 => Some(CommandFailureCode::CredentialSetupRequired),
        5 => Some(CommandFailureCode::ConnectionsRequired),
        6 => Some(CommandFailureCode::AgentUnavailable),
        7 => Some(CommandFailureCode::TargetTurnChanged),
        8 => Some(CommandFailureCode::RuntimeUnavailable),
        9 => Some(CommandFailureCode::RuntimeLost),
        10 => Some(CommandFailureCode::ExecutionFailed),
        11 => Some(CommandFailureCode::OwnerBudgetExhausted),
        12 => Some(CommandFailureCode::TurnBudgetExhausted),
        13 => Some(CommandFailureCode::BudgetUnavailable),
        14 => Some(CommandFailureCode::PlatformBudgetExhausted),
        15 => Some(CommandFailureCode::SessionCapacityUnavailable),
        _ => None,
    }
}

}
