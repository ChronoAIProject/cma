use super::authority_mode_result;

verus! {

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
