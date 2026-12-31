//! Decisions made while assigning the Codex Home and launch plan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_plan_spec.rs");

use super::home_identity::codex_skill_digest;
use cma_runtime_wire::provider_finality::identifier;

// Rule — Recognize an archive digest and a source containing at least one non-whitespace scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures codex_skill_claim_rule(digest, source, result)))]
pub fn codex_skill_claim(digest: &[u8], source: &str) -> bool {
    if !codex_skill_digest(digest) {
        return false;
    }
    let mut scalars = source.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            super::home_identity::codex_skill_digest_rule(digest, true),
            codex_skill_source_prefix(
                source@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars),
            ),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return false;
        };
        if !scalar.is_whitespace() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let remaining = vstd::std_specs::iter::IteratorSpec::remaining(&scalars);
                let index = source@.len() - remaining.len() - 1;
                assert(0 <= index < source@.len());
                assert(source@[index] == scalar);
                assert(exists |i: int| 0 <= i < source@.len()
                    && !(#[trigger] source@[i]).is_whitespace());
            }
            return true;
        }
    }
}

// Rule — Use the original UTF-8 string, trimming policy and 256-byte name limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures codex_skill_name_rule(name, result)))]
pub fn codex_skill_name(name: &str) -> bool {
    name.len() <= 256 && identifier(name)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures codex_fallback_link_rule(id_present, name_present, result)))]
pub fn codex_fallback_link(id_present: bool, name_present: bool) -> bool {
    !(id_present || name_present)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CodexLaunchPlan {
    IsolatedManaged,
    SharedManaged,
    SharedCredential,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures codex_launch_plan_rule(isolated, own_credential, result)))]
pub fn codex_launch_plan(isolated: bool, own_credential: bool) -> Option<CodexLaunchPlan> {
    match (isolated, own_credential) {
        (true, false) => Some(CodexLaunchPlan::IsolatedManaged),
        (false, false) => Some(CodexLaunchPlan::SharedManaged),
        (false, true) => Some(CodexLaunchPlan::SharedCredential),
        (true, true) => None,
    }
}
