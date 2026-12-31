use super::{config_validation::strict_env, feature_switches, features};

// formal: core — Use the standard environment lookup and proved numbered bundle order for migration. | feature_bundle_decision::numbered_bundle_sources
pub fn migration_lookup() -> Result<impl FnMut(&str) -> Result<Option<String>, String>, String> {
    feature_switches::with_bundle(strict_env, feature_switches::env_names())
}

// formal: core — Forward the requested migration setting to the proved strict switch lookup. | feature_validation::strict_switch
pub fn migration_flag(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
) -> Result<bool, String> {
    features::flag(lookup, key)
}
