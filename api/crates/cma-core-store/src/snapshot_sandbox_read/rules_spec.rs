verus! {

pub open spec fn snapshot_batch_rule(snapshot: bool, batched: bool, result: bool) -> bool {
    &&& (result ==> snapshot)
    &&& (result ==> batched)
    &&& (snapshot && batched ==> result)
}

pub open spec fn renewal_notice_target_rule<S>(visible: bool, sandbox: S, result: Option<S>) -> bool {
    if visible { result == Some(sandbox) } else { result is None }
}

pub open spec fn renewal_notice_result_rule<A, E>(read: Option<Result<Option<A>, E>>, result: Result<(bool, Option<A>), E>) -> bool {
    match read {
        None => result == Ok::<(bool, Option<A>), E>((false, None)),
        Some(Ok(agent)) => result == Ok::<(bool, Option<A>), E>((true, agent)),
        Some(Err(error)) => result == Err::<(bool, Option<A>), E>(error),
    }
}

}
