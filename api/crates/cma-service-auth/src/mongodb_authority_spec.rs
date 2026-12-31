pub use environment::resolve_env_observation;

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

}
