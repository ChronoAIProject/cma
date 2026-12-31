verus! {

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
