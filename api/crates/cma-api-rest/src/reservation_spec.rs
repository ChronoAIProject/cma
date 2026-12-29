verus! {

pub open spec fn reservation_action_rule<T>(input: Reservation<T>, result: ReservationAction<T>) -> bool {
    &&& ((result is Execute) <==> (input is Acquired))
    &&& ((result is Replay) <==> (input is Complete))
    &&& match (input, result) {
        (Reservation::Complete(bytes), ReservationAction::Replay(replay)) => replay == bytes,
        _ => true,
    }
    &&& ((result == ReservationAction::Fenced(IdempotencyProblem::Pending)) <==> (input is Pending))
    &&& ((result == ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)) <==> (input is RecoveryRequired))
    &&& ((result == ReservationAction::Refuse(IdempotencyProblem::Reused)) <==> (input is FingerprintMismatch))
}

}
