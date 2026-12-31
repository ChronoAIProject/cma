#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_paths_spec.rs");

// Rule — Keep the original provider root, then the Agent slot and Home directory.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures codex_prepared_home_rule(root, slot, path@)))]
pub fn prepared_agent_home(root: &str, slot: &str) -> String {
    let mut path = root.to_owned();
    path.push_str("/");
    path.push_str(slot);
    path.push_str("/home");
    path
}

// Rule — A Home is bound to the complete path for its original Agent slot.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_home_binding_rule(root, slot, home, allowed)))]
pub fn codex_home_binding(root: &str, slot: &str, home: &str) -> bool {
    prepared_agent_home(root, slot).as_str() == home
}
