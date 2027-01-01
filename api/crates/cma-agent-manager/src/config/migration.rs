use super::{config_validation::strict_env, feature_switches, features};

// formal: blocked — Construct the lookup by enumerating the environment and loading the switch bundle. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
pub fn migration_lookup() -> Result<impl FnMut(&str) -> Result<Option<String>, String>, String> {
    feature_switches::with_bundle(strict_env, feature_switches::env_names())
}

// formal: blocked — Delegate to the startup flag lookup and its proved boolean validator. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
pub fn migration_flag(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
) -> Result<bool, String> {
    features::flag(lookup, key)
}
