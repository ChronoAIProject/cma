verus! {

pub open spec fn settlement_io_rule(observation: IoObservation, failure: Option<Failure>) -> bool {
    &&& (failure.is_none() <==> observation is Other)
    &&& (failure == Some(Failure::Deadline) <==> observation is Timeout)
    &&& (failure == Some(Failure::Unavailable) <==> !(observation is Other || observation is Timeout))
}

pub open spec fn reqwest_timeout_rule(timed_out: bool, failure: Option<Failure>) -> bool {
    failure == if timed_out { Some(Failure::Deadline) } else { None }
}

pub open spec fn settlement_hyper_rule(
    parse: bool, user: bool, timeout: bool, closed: bool, incomplete: bool, failure: Option<Failure>,
) -> bool {
    let invalid = parse || user;
    let unavailable = closed || incomplete;
    &&& (failure == Some(Failure::Invalid) <==> invalid)
    &&& (failure == Some(Failure::Deadline) <==> !invalid && timeout)
    &&& (failure == Some(Failure::Unavailable) <==> !invalid && !timeout && unavailable)
    &&& (failure.is_none() <==> !invalid && !timeout && !unavailable)
}

pub open spec fn settlement_status_rule(status: u16, failure: Failure) -> bool {
    let deadline = set![408u16, 504u16].contains(status);
    let unavailable = set![429u16, 502u16, 503u16].contains(status);
    let invalid = set![400u16, 401u16, 403u16, 405u16, 409u16, 422u16].contains(status);
    &&& (failure is Deadline <==> deadline)
    &&& (failure is Unavailable <==> unavailable)
    &&& (failure is Invalid <==> invalid)
    &&& (failure is Unclassified <==> !deadline && !unavailable && !invalid)
}

pub open spec fn settlement_terminal_rule(failure: Failure, retained: Option<Failure>) -> bool {
    &&& (retained.is_none() <==> failure is Deadline || failure is Unavailable)
    &&& (retained.is_some() ==> retained.unwrap() == failure)
}


pub open spec fn settlement_kube_rule(observation: KubeObservation, failure: Failure) -> bool {
    &&& (observation is InvalidRequest ==> failure is Invalid)
    &&& (observation is IncompatibleUpgrade ==> failure is IncompatibleProtocol)
    &&& (observation matches KubeObservation::Status(status) ==> settlement_status_rule(status, failure))
}

}
