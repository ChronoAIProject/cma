//! Provider receipt validation shared by Sandbox allocation and finality.

use cma_runtime_wire::agent_sandbox::model::dns_label;

use crate::runtime_startup_policy::image_matching::image_bytes_match_at;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_finality_spec.rs");

mod identity;
mod receipts;
pub use identity::{same_provision_identity, ProvisionIdentity};
pub mod validation;

pub use receipts::{RuntimeFinalityReceipt, RuntimeProviderIncarnation, RuntimeProvisionReceipt};

// Rule — Match a plain provider name or the exact native Sandbox name and UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == provider_handle_matches_rule(handle, name, uid)))]
pub fn provider_handle_matches(handle: &str, name: &str, uid: &str) -> bool {
    if handle == name {
        return true;
    }
    if !dns_label(name) || !dns_label(uid) {
        return false;
    }

    let handle_bytes = handle.as_bytes();
    let name_bytes = name.as_bytes();
    let uid_bytes = uid.as_bytes();
    let prefix = [
        b'a', b'g', b'e', b'n', b't', b'-', b's', b'a', b'n', b'd', b'b', b'o', b'x', b':',
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(handle_bytes@ == handle.spec_bytes());
        assert(name_bytes@ == name.spec_bytes());
        assert(uid_bytes@ == uid.spec_bytes());
        assert(prefix@ =~= seq![97u8, 103, 101, 110, 116, 45, 115, 97, 110, 100, 98, 111, 120, 58]);
    }
    let separator = prefix.len() + name_bytes.len();
    let uid_start = separator + 1;
    handle_bytes.len() == uid_start + uid_bytes.len()
        && image_bytes_match_at(handle_bytes, 0, &prefix)
        && image_bytes_match_at(handle_bytes, prefix.len(), name_bytes)
        && handle_bytes[separator] == b':'
        && image_bytes_match_at(handle_bytes, uid_start, uid_bytes)
}
