verus! {

pub open spec fn restart_request_rule<R>(stored: Option<R>, result: Requested<R>) -> bool {
    match stored {
        Some(record) => result == Requested::Repeated(record),
        None => result is New,
    }
}

pub open spec fn restart_refusal_rule<D, E>(refused: Refused<D, E>, result: RefusedStep<D, E>) -> bool {
    match refused {
        Refused::Domain(error) => result == RefusedStep::<D, E>::Refuse(error),
        Refused::Driver { error, transient, taken } => if transient || taken { result is Again } else { result == RefusedStep::<D, E>::Fail(error) },
    }
}

} // verus!
