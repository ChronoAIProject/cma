verus! {

pub open spec fn credit_interrupt_saved_target_rule(
    saved: &CreditStopTarget, requested: &CreditStopTarget, payer: &str, owner: &str, matched: bool,
) -> bool {
    let original = (saved.sandbox.0@, saved.sandbox_created_at@, saved.runtime_generation);
    let candidate = (requested.sandbox.0@, requested.sandbox_created_at@, requested.runtime_generation);
    let action = match (&saved.action, &requested.action) {
        (CreditStopAction::Pause, CreditStopAction::Pause) => true,
        (
            CreditStopAction::Interrupt { agent, agent_created_at, agent_runtime_generation, turn },
            CreditStopAction::Interrupt {
                agent: expected, agent_created_at: birth, agent_runtime_generation: generation, turn: sequence,
            },
        ) => (agent.0@, agent_created_at@, *agent_runtime_generation, *turn)
            == (expected.0@, birth@, *generation, *sequence),
        _ => false,
    };
    matched <==> (payer@ == owner@ && original == candidate && action)
}

pub open spec fn credit_interrupt_personal_policy_rule<E>(
    personal: Option<Result<bool, E>>, allowed: bool,
) -> bool {
    allowed <==> (personal.is_none() || personal matches Some(Ok(true)))
}

pub open spec fn credit_interrupt_apply_rule(
    result: CreditInterruptApplyResult, effect: CreditInterruptApplyEffect,
) -> bool {
    &&& ((effect is StagedPending) <==> (result is Existing))
    &&& ((effect is StandingUnconfirmed) <==> (result is NotAdmitted))
    &&& ((effect is Corrupt) <==> (result is Missing || result is MissingAfterOutputAdvance))
}

pub open spec fn credit_interrupt_attempt_rule<R, S>(
    current: Option<CreditInterruptAttempt<R, S>>, step: CreditInterruptReservationStep<R, S>,
) -> bool {
    match current {
        None => step matches CreditInterruptReservationStep::Reserve { attempt, source }
            && attempt == 0 && source.is_none(),
        Some(previous) => {
            if previous.completed {
                step matches CreditInterruptReservationStep::Replay(replayed) && replayed == previous.receipt
            } else if !previous.undispatched_refusal {
                step is Pending
            } else if previous.attempt < i64::MAX as u64 {
                step matches CreditInterruptReservationStep::Reserve { attempt: next, source: bound }
                    && next as int == previous.attempt as int + 1 && bound == Some(previous.source)
            } else {
                step is AttemptExhausted
            }
        }
    }
}

pub open spec fn credit_interrupt_source_count_rule(
    count: usize, route: CreditInterruptSourceCount,
) -> bool {
    &&& ((route is Missing) <==> count == 0)
    &&& ((route is Single) <==> count == 1)
    &&& ((route is Conflicting) <==> count >= 2)
}

pub open spec fn credit_interrupt_source_rule(
    saved: Option<(&str, &str)>, command: &str, response: &str, accepted: bool,
) -> bool {
    accepted <==> (saved.is_none()
        || (saved matches Some((id, key)) && (id@, key@) == (command@, response@)))
}

}
