verus! {

pub open spec fn connection_visit_progress_rule<Error>(
    observation: ConnectionVisitObservation<Error>,
    agent: &str, promoted: bool, resumable: bool,
    result: Result<ConnectionVisitProgress<'_>, Error>,
) -> bool {
    match observation {
        ConnectionVisitObservation::Refused(error) => result == Err(error),
        _ => match result {
            Ok(progress) => {
                &&& progress.warn == (observation is Corrupt)
                &&& progress.resume_in_order == promoted
                &&& progress.cursor == if resumable && !promoted { Some(agent) } else { None }
            }
            Err(_) => false,
        },
    }
}

}
