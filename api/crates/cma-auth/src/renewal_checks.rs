//! Decisions made between reads of a retained credential.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("renewal_checks_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeasePoint {
    Row {
        incarnation: bool,
        generation: bool,
        first: bool,
        due: Option<bool>,
        tokens: bool,
        had_handle: bool,
        handle: Option<bool>,
        lease: Option<Option<bool>>,
    },
    Written {
        replaced: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseStep {
    Adopt,
    CheckDue,
    Reject,
    CheckExpiry,
    Wait,
    Write,
    Owned,
}

// Rule — Adopt a successor or an ordinary row outside the renewal window before checking edits. Wait on a live lease or a lost write and claim only after a successful write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_step_rule(point, result)))]
pub fn lease_step(point: LeasePoint) -> LeaseStep {
    use LeaseStep::*;
    match point {
        LeasePoint::Row {
            incarnation,
            generation,
            first,
            due,
            tokens,
            had_handle,
            handle,
            lease,
        } => {
            if !incarnation || !generation {
                Adopt
            } else if !first && due.is_none() {
                CheckDue
            } else if !first && matches!(due, Some(false)) {
                Adopt
            } else if !tokens || handle.is_some() != had_handle || matches!(handle, Some(false)) {
                Reject
            } else {
                match lease {
                    Some(None) => CheckExpiry,
                    Some(Some(true)) => Wait,
                    _ => Write,
                }
            }
        }
        LeasePoint::Written { replaced } => {
            if replaced {
                Owned
            } else {
                Wait
            }
        }
    }
}

// Rule — Completion and release require the original incarnation, generation and holder, independently of the remaining lease lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_matches_rule(incarnation, generation, holder, result)))]
pub fn lease_matches(incarnation: bool, generation: bool, holder: bool) -> bool {
    incarnation && generation && holder
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyPoint {
    Selected {
        token: bool,
    },
    Missing,
    Row {
        owner: bool,
        incarnation: bool,
        generation: bool,
        token: Option<(bool, bool)>,
        exact: bool,
        live: Option<bool>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyStep {
    Read,
    Missing,
    CheckExpiry,
    Changed,
    Retain,
}

// Rule — Read only for a selected token. Distinguish a missing row from a changed credential and require a live matching token with equal expiry in exact mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_step_rule(point, result)))]
pub fn custody_step(point: CustodyPoint) -> CustodyStep {
    use CustodyStep::*;
    match point {
        CustodyPoint::Selected { token: true } => Read,
        CustodyPoint::Selected { token: false } | CustodyPoint::Missing => Missing,
        CustodyPoint::Row {
            owner,
            incarnation,
            generation,
            token,
            exact,
            live,
        } => match token {
            Some((same, expiry)) if owner && incarnation && generation && same => match live {
                None => CheckExpiry,
                Some(true) if !exact || expiry => Retain,
                _ => Changed,
            },
            _ => Changed,
        },
    }
}

// Rule — Ignore leading HTTP whitespace and match exactly the ASCII multipart/ prefix without regard to letter case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures multipart_prefix_rule(bytes, result)))]
pub fn multipart_prefix(bytes: &[u8]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len(), media_prefix(bytes@, 0) == media_prefix(bytes@, i as int),
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    bytes.len() - i >= 10
        && matches!(bytes[i], b'm' | b'M')
        && matches!(bytes[i + 1], b'u' | b'U')
        && matches!(bytes[i + 2], b'l' | b'L')
        && matches!(bytes[i + 3], b't' | b'T')
        && matches!(bytes[i + 4], b'i' | b'I')
        && matches!(bytes[i + 5], b'p' | b'P')
        && matches!(bytes[i + 6], b'a' | b'A')
        && matches!(bytes[i + 7], b'r' | b'R')
        && matches!(bytes[i + 8], b't' | b'T')
        && bytes[i + 9] == b'/'
}
