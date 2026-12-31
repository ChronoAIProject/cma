#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("filesystem_policy_spec.rs");

// Rule — Keep every supplied path and append the two provider credential paths in order for non-owners.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    codex_filesystem_paths_rule(owner_access, old(protected_paths)@, final(protected_paths)@)
))]
pub fn protect_provider_credentials(owner_access: bool, protected_paths: &mut Vec<String>) {
    if !owner_access {
        protected_paths.push(".codex/auth.json".to_owned());
        protected_paths.push("cma/.codex/auth.json".to_owned());
    }
}
