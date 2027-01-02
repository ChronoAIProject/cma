verus! {

pub open spec fn repository_probe_result<R, B>(
    selected: Option<R>, broker: Option<B>, result: Result<Option<(R, B)>, MissingRepositoryBroker>,
) -> bool {
    &&& (result == Ok(None) <==> selected is None)
    &&& (selected matches Some(repository) && broker matches Some(available)
        ==> result == Ok(Some((repository, available))))
    &&& (selected is Some && broker is None ==> result == Err(MissingRepositoryBroker))
}

}
