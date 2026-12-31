//! Decisions made while assigning the Codex Home and launch plan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_plan_spec.rs");

use super::home_identity::codex_skill_digest;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures codex_skill_claim_rule(digest, source, result)))]
pub fn codex_skill_claim(digest: &[u8], source: &str) -> bool {
    codex_skill_digest(digest) && !source.is_empty()
}

// Rust's `char::is_control` uses Unicode General Category Cc, the C0 and C1 controls.
// https://doc.rust-lang.org/std/primitive.char.html#method.is_control
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures codex_skill_name_rule(bytes@, trimmed_length, result)))]
pub fn codex_skill_name(bytes: &[u8], trimmed_length: usize) -> bool {
    if bytes.is_empty() || bytes.len() > 256 || bytes.len() != trimmed_length {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> !#[trigger] codex_control_at(bytes@, i),
    ))]
    for index in 0..bytes.len() {
        let byte = bytes[index];
        if byte < 0x20 || byte == 0x7f {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < bytes@.len() && #[trigger] codex_control_at(bytes@, i)) by {
                    assert(0 <= (index as int) < bytes@.len());
                    assert(codex_control_at(bytes@, index as int));
                };
            }
            return false;
        }
        if byte == 0xc2 && index + 1 < bytes.len() {
            let next = bytes[index + 1];
            if 0x80 <= next && next <= 0x9f {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(exists |i: int| 0 <= i < bytes@.len() && #[trigger] codex_control_at(bytes@, i)) by {
                        assert(0 <= (index as int) < bytes@.len());
                        assert(codex_control_at(bytes@, index as int));
                    };
                }
                return false;
            }
        }
    }
    true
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
