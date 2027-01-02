verus! {

pub open spec fn repository_probe_result<R, B>(
    selected: Option<R>, broker: Option<B>, result: Result<Option<(R, B)>, MissingRepositoryBroker>,
) -> bool {
    match result {
        Ok(None) => selected is None,
        Ok(Some((repository, available))) => selected == Some(repository) && broker == Some(available),
        Err(_) => selected is Some && broker is None,
    }
}

}
