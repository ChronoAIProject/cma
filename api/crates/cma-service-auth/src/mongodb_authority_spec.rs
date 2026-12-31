verus! {

pub open spec fn authority_mode_result(
    value: Option<&str>,
    result: Result<MongoAuthorityMode, &'static str>,
) -> bool {
    match value {
        None => result == Ok(MongoAuthorityMode::Isolated),
        Some(text) if text@ == "isolated"@ => result == Ok(MongoAuthorityMode::Isolated),
        Some(text) if text@ == "shared-schema"@ => result == Ok(MongoAuthorityMode::SharedSchema),
        Some(_) => result == Err("MongoDB authority mode must be isolated or shared-schema"),
    }
}

pub open spec fn authority_environment_result(
    observed: Result<Option<&str>, ()>,
    result: Result<MongoAuthorityMode, &'static str>,
) -> bool {
    match observed {
        Ok(text) => authority_mode_result(text, result),
        Err(()) => result == Err("MongoDB authority mode must be valid UTF-8"),
    }
}

}
