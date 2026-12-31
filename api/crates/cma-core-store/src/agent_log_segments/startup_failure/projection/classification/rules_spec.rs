verus! {

pub open spec fn startup_failure_rule<S>(
    cause: RollbackCause, skill: Option<S>, failure: Result<StartupFailure<S>, &'static str>,
) -> bool {
    match cause {
        RollbackCause::Deadline => if skill is None {
            failure matches Ok(StartupFailure::Named(class, detail)) && class@ == "agent_startup_deadline"@
                && detail@ == "The admitted Agent startup deadline elapsed"@
        } else {
            failure matches Err(reason) && reason@ == "Deadline rollback has an Agent skill refusal"@
        },
        RollbackCause::EffectRefused => match skill {
            Some(skill) => failure matches Ok(StartupFailure::Skill(kept)) && kept == skill,
            None => failure matches Ok(StartupFailure::Named(class, detail)) && class@ == "agent_startup_refused"@
                && detail@ == "The receiver refused the admitted Agent startup"@,
        },
        RollbackCause::CreateCredentialExpiry => failure matches Err(reason)
            && reason@ == "Sandbox credential expiry cannot roll back Agent startup"@,
    }
}

pub open spec fn startup_settlement_rule(refusal: CommandRefusal, overtaken: bool) -> bool {
    overtaken == !(refusal is Other)
}

}
