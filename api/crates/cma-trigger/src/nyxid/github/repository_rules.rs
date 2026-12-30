//! Live scope, repository authority, and immutable reference decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("repository_rules_spec.rs");

// Rule — The recorded OAuth observation is usable only for an active valid
// catalog connection with wholly valid scope tokens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_recorded_scope_result(active,catalog_valid,scopes_valid,result)))]
pub fn github_recorded_scope_allowed(
    active: bool,
    catalog_valid: bool,
    scopes_valid: bool,
) -> bool {
    active && catalog_valid && scopes_valid
}

// Rule — A disagreement between live and recorded scope never grants authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_scope_agreement_result(recorded,observed,result)))]
pub fn github_scope_agreement(recorded: bool, observed: bool) -> Option<bool> {
    if recorded == observed {
        Some(observed)
    } else {
        None
    }
}

// Rule — Require the requested repository name and enabled state. Public write
// additionally requires a public, unarchived repository and push permission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_repository_result(public_write,name_matches,disabled,private,archived,push,result)))]
pub fn github_repository_usable(
    public_write: bool,
    name_matches: bool,
    disabled: bool,
    private: bool,
    archived: bool,
    push: bool,
) -> bool {
    name_matches && !disabled && (!public_write || (!private && !archived && push))
}

// Rule — A pin outranks the requested reference, which outranks the default.
// The selected value must be a nonempty reference of at most 255 UTF-8 bytes.
#[allow(
    clippy::needless_as_bytes,
    reason = "The proof uses the actual UTF-8 byte slice length"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_reference_result(pinned,requested,default,result)))]
pub fn github_reference<'a>(
    pinned: Option<&'a str>,
    requested: Option<&'a str>,
    default: &'a str,
) -> Option<&'a str> {
    let selected = match (pinned, requested) {
        (Some(pin), _) => pin,
        (None, Some(reference)) => reference,
        (None, None) => default,
    };
    let byte_count = selected.as_bytes().len();
    if 0 < byte_count && byte_count <= 255 {
        Some(selected)
    } else {
        None
    }
}

// Rule — Commit evidence names a hexadecimal Git object ID. A supplied
// pin must name the same object, ignoring ASCII letter case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_commit_result(value,pinned,result)))]
pub fn github_commit_evidence_valid(value: &[u8], pinned: Option<&[u8]>) -> bool {
    if !matches!(value.len(), 40 | 64) {
        return false;
    }
    if let Some(pin) = pinned {
        if pin.len() != value.len() {
            return false;
        }
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(), value.len() == 40 || value.len() == 64,
            pinned is Some ==> pinned->0@.len() == value@.len(),
            forall|i:int| 0 <= i < index ==> github_commit_hex(#[trigger] value@[i]),
            forall|i:int| 0 <= i < index ==> github_commit_pin_byte(pinned, i, #[trigger] value@[i]),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        if !byte.is_ascii_hexdigit() {
            return false;
        }
        if let Some(pin) = pinned {
            let observed = byte;
            let expected = pin[index];
            let actual = if matches!(observed, b'A'..=b'Z') {
                observed + 32
            } else {
                observed
            };
            let target = if matches!(expected, b'A'..=b'Z') {
                expected + 32
            } else {
                expected
            };
            if actual != target {
                return false;
            }
        }
        index += 1;
    }
    true
}
