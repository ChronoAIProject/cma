use super::*;

pub(crate) fn migration_lookup(
) -> Result<impl FnMut(&str) -> Result<Option<String>, String>, String> {
    feature_switches::with_bundle(strict_env, feature_switches::env_names())
}

pub(crate) fn migration_flag(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
) -> Result<bool, String> {
    features::flag(lookup, key)
}
