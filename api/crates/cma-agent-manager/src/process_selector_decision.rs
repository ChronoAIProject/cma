//! Validate exact audit subjects and split the staging suggestion target.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("process_selector_decision_spec.rs");

use crate::access_config_decision::valid_access_agent_id;
use crate::startup_gate_decision::canonical_canary_id;

// Rule — A service subject has 1–256 bytes, no edge whitespace, and no Unicode control character.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures audit_subject_rule(raw, valid),
))]
pub fn audit_subject_valid(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 256 {
        return false;
    }
    let mut chars = raw.chars();
    let mut first = true;
    let mut last_whitespace = false;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut seen = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= raw.len() <= 256,
            0 <= seen <= raw@.len(),
            chars.remaining() == raw@.skip(seen),
            first == (seen == 0),
            seen > 0 ==> !raw@[0].is_whitespace(),
            seen > 0 ==> last_whitespace == raw@[seen - 1].is_whitespace(),
            forall|i: int| 0 <= i < seen ==> !audit_control(#[trigger] raw@[i]),
        decreases chars.remaining().len(),
    ))]
    loop {
        let Some(ch) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(seen == raw@.len()); }
            return !last_whitespace;
        };
        let whitespace = ch.is_whitespace();
        let code = ch as u32;
        // Rust char::is_control tests Unicode General_Category=Cc.
        // https://doc.rust-lang.org/std/primitive.char.html#method.is_control
        if code <= 0x1f || matches!(code, 0x7f..=0x9f) || (first && whitespace) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(ch == raw@[seen]);
                assert(audit_control(ch) || (seen == 0 && raw@[0].is_whitespace()));
            }
            return false;
        }
        first = false;
        last_whitespace = whitespace;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(ch == raw@[seen]);
            assert(!audit_control(ch));
            assert(chars.remaining() =~= raw@.skip(seen + 1));
            seen = seen + 1;
        }
    }
}

// Rule — A staged suggestion target puts the exact Sandbox ID before the exact Agent ID.
#[cfg_attr(verus_keep_ghost, verus_spec(separator => ensures suggestion_target_rule(raw@, separator)))]
pub fn suggestion_target_separator(raw: &[u8]) -> Option<usize> {
    if raw.len() != 73 || raw[36] != b',' {
        return None;
    }
    if !canonical_canary_id(&raw[..36]) || !valid_access_agent_id(&raw[37..73]) {
        return None;
    }
    Some(36)
}
