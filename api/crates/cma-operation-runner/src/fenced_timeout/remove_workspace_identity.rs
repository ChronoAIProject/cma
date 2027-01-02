//! Decode a Workspace removal identity before either store can take custody.

use cma_runtime_wire::agent_process_identity::parse_decimal;
use cma_sandbox_domain::lease::RemovalIdentity;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_identity_spec.rs");

// Rule — Return the remaining bytes only when the requested prefix matches exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_suffix_rule(raw@, prefix@, result)))]
pub fn removal_suffix<'a>(raw: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if raw.len() < prefix.len() {
        return None;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix.len() <= raw.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] raw@[i] == prefix@[i],
    ))]
    for index in 0..prefix.len() {
        if raw[index] != prefix[index] {
            return None;
        }
    }
    Some(&raw[prefix.len()..])
}

// Rule — Decode only this Workspace's admitted removal or predecessor-fence restart identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_removal_identity_rule(workspace, operation_id, result)))]
pub fn scoped_removal_identity(workspace: &str, operation_id: &str) -> Option<RemovalIdentity> {
    let mut prefix = "workspace:".to_owned();
    prefix.push_str(workspace);
    let remainder = removal_suffix(operation_id.as_bytes(), prefix.as_str().as_bytes())?;
    let (digits, predecessor) = match removal_suffix(remainder, b":remove:") {
        Some(digits) => (digits, false),
        None => (removal_suffix(remainder, b":remove-after:")?, true),
    };
    let number = parse_removal_number(digits)?;
    Some(if predecessor {
        RemovalIdentity::PredecessorFence(number)
    } else {
        RemovalIdentity::Revision(number)
    })
}

// Rule — Decode a canonical positive decimal, including the exact revision one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_number_result(digits@, result)))]
pub fn parse_removal_number(digits: &[u8]) -> Option<u64> {
    if digits.len() == 1 && digits[0] == b'1' {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(digits@ =~= seq![b'1']); }
        Some(1)
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(!(digits@ =~= seq![b'1'])); }
        parse_decimal(digits)
    }
}
