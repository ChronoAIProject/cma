#[cfg(verus_keep_ghost)]
use super::authority_environment_result;
use super::MongoAuthorityMode;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Rule — Only a present, exact shared-schema label can grant shared authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_environment_result(observed, result)))]
pub fn resolve_env_observation(
    observed: Result<Option<&str>, ()>,
) -> Result<MongoAuthorityMode, &'static str> {
    match observed {
        Ok(text) => MongoAuthorityMode::parse(text),
        Err(()) => Err("MongoDB authority mode must be valid UTF-8"),
    }
}
