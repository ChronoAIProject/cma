verus! {

pub open spec fn reservation_action_rule<T>(input: Reservation<T>, result: ReservationAction<T>) -> bool {
    &&& ((result is Execute) <==> (input is Acquired))
    &&& ((result is Replay) <==> (input is Complete))
    &&& (result is Replay ==> result->Replay_0 == input->Complete_0)
    &&& ((result == ReservationAction::Fenced(IdempotencyProblem::Pending)) <==> (input is Pending))
    &&& ((result == ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)) <==> (input is RecoveryRequired))
    &&& ((result == ReservationAction::Refuse(IdempotencyProblem::Reused)) <==> (input is FingerprintMismatch))
}

}
