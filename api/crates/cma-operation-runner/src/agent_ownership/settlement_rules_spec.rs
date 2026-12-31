verus! {

pub open spec fn due_successor_read_result(unfinished: bool, draining: bool, receiver_failed: bool, due: bool) -> bool {
    due <==> unfinished || draining || receiver_failed
}

pub open spec fn successor_read_result(read: Result<(Option<Settlement>, bool), OwnershipError>, end: SuccessorRead) -> bool {
    let proven = read matches Ok(found) && found.0 is Some && found.1;
    &&& (end is Finish <==> proven)
    &&& (proven ==> end == SuccessorRead::Finish(read->Ok_0.0->Some_0))
    &&& (end is FallBack <==> (read is Ok && !proven) || (read matches Err(error) && error is Unavailable))
    &&& (read matches Err(error) ==> error is Unavailable || end == SuccessorRead::Refuse(error))
}

pub open spec fn release_admission_result(receiver_failure: Option<OwnershipError>, admitted: Result<(), OwnershipError>) -> bool {
    &&& (admitted is Ok <==> receiver_failure is None)
    &&& (receiver_failure matches Some(error) ==> admitted == Err::<(), OwnershipError>(error))
}

pub open spec fn due_recovery_wake_result(settlement: Settlement, receiver_cancelled: bool, serving: bool, due: bool) -> bool {
    due <==> settlement is Released && receiver_cancelled && serving
}

pub open spec fn current_registration_result(current: bool, confirmation: Option<ReceiverConfirmationCustody>, count: usize, limit: usize, registration: ReceiverRegistration) -> bool {
    &&& (!current ==> registration is Refuse)
    &&& (current ==> crate::ownership::receiver_registration_result(confirmation, count, limit, registration))
}

pub open spec fn challenge_end_result(caller_ns: i128, owner_ns: Option<i128>, stored: bool, end: Option<ChallengeEnd>) -> bool {
    &&& (end is Some <==> stored && caller_ns > 0 && (owner_ns matches Some(owner_ns) && owner_ns > 0))
    &&& (end matches Some(end) ==> (end is Owner <==> owner_ns->Some_0 < caller_ns))
}

pub open spec fn challenge_path_result<Write>(contained: bool, write: Option<Write>, path: ChallengePath<Write>) -> bool {
    &&& (write matches Some(write) ==> path == if contained { ChallengePath::Retained(write) } else { ChallengePath::Issued(write) })
    &&& (write is None ==> path == if contained { ChallengePath::<Write>::Owned } else { ChallengePath::<Write>::Direct })
}

pub open spec fn timely_challenge_result(remaining_ns: i128, current: bool, timely: bool) -> bool {
    timely <==> remaining_ns > 0 && current
}

pub open spec fn stopped_receiver_result<Cleanup, Failure>(lookup: Result<Option<Cleanup>, Failure>, receiver: StoppedReceiver<Cleanup, Failure>) -> bool {
    &&& (receiver is AskLive <==> lookup matches Ok(None))
    &&& (lookup matches Ok(Some(cleanup)) ==> receiver == StoppedReceiver::<Cleanup, Failure>::Settled(cleanup))
    &&& (lookup matches Err(failure) ==> receiver == StoppedReceiver::<Cleanup, Failure>::Failed(failure))
}

pub open spec fn leaving_receiver_result(cleanup: ReceiverCleanup, leaves: bool) -> bool {
    leaves <==> !(cleanup is NoReceiver)
}

pub open spec fn first_error_result<E>(first: Option<E>, next: E, kept: E) -> bool {
    kept == match first { Some(first) => first, None => next }
}

pub open spec fn first_terminal_result<Failure>(receivers: &[(&str, Option<Failure>)], first: Option<(&str, Failure)>) -> bool {
    &&& (first is None <==> forall|i: int| 0 <= i < receivers@.len() ==> (#[trigger] receivers@[i]).1 is None)
    &&& (first matches Some(kept) ==> exists|at: int| 0 <= at < receivers@.len() && #[trigger] receivers@[at] == (kept.0, Some(kept.1))
        && forall|i: int| 0 <= i < at ==> (#[trigger] receivers@[i]).1 is None)
}

}
