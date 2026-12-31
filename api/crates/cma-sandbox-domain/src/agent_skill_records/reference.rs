use cma_sandbox_contract::provider_selection::AgentProvider;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reference_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures live_skill_id_rule(id, valid)))]
pub fn valid_live_skill_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 || bytes[0] == b'.' {
        return false;
    }
    let [first, second] = AgentProvider::reserved_skill_array();
    if id == first || id == second {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes@ == id.spec_bytes(),
            0 < bytes.len() <= 64, bytes@[0] != b'.',
            id@ != "nyxid"@, id@ != "ornn-agent-manual-cli"@,
            forall|i: int| 0 <= i < index ==> live_skill_id_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'0' <= byte && byte <= b'9')
            || (b'A' <= byte && byte <= b'Z')
            || (b'a' <= byte && byte <= b'z')
            || byte == b'-'
            || byte == b'_'
            || byte == b'.')
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures live_skill_version_rule(version, valid)))]
pub fn valid_live_skill_version(version: Option<&str>) -> bool {
    let Some(version) = version else {
        return false;
    };
    let mut chars = version.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first != '@'
        && !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && crate::turn_timeout::approval_checks::identifier(version, 256)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures live_skill_reference_rule(id, version, valid)))]
pub fn valid_live_skill_reference(id: &str, version: Option<&str>) -> bool {
    valid_live_skill_id(id) && valid_live_skill_version(version)
}
