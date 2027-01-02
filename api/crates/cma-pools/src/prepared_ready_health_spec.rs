verus! {

pub open spec fn health_runner_installed_rule<R>(stored: Result<(), R>, result: bool) -> bool {
    result <==> stored.is_ok()
}

pub open spec fn ready_health_step_rule<T, E>(claim: Result<Option<T>, E>, result: ReadyHealthStep<T, E>) -> bool {
    &&& (result is Run <==> (claim matches Ok(Some(_))))
    &&& (result is Skip <==> claim == Ok(None))
    &&& (result is ClaimFailed <==> claim.is_err())
    &&& (result matches ReadyHealthStep::Run(record) ==> claim == Ok(Some(record)))
    &&& (result matches ReadyHealthStep::ClaimFailed(error) ==> claim == Err(error))
}

}
