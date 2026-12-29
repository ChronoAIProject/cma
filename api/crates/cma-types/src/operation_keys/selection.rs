//! Decisions over CRC values, component bytes, and hexadecimal output.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

use super::SHARD_BUCKET_COUNT;

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures shard(crc, r)))]
pub fn bucket(crc: u32) -> u16 {
    (crc % u32::from(SHARD_BUCKET_COUNT)) as u16
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Encoding {
    Legacy,
    Framed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures scope_encoding(owner, route, r)))]
pub fn ingress(owner: &[u8], route: &[u8]) -> Encoding {
    if owner.contains(&b':') || route.contains(&b':') {
        Encoding::Framed
    } else {
        Encoding::Legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Action {
    Default,
    Profile(u16),
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures bootstrap(index, r)))]
pub fn workspace(index: u16) -> Action {
    match index {
        0 => Action::Default,
        _ => Action::Profile(index),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Name {
    Workspace,
    PoolClaim,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures name_prefix(hex, kind, r)))]
pub fn prefix(hex: &[u8; 64], kind: Name) -> &[u8] {
    let end = match kind {
        Name::Workspace => 60,
        Name::PoolClaim => 48,
    };
    &hex[..end]
}

// Send each field verbatim after its eight-byte big-endian length.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures next_frame(parts, i, r)))]
pub fn frame<'a>(parts: &[&'a [u8]], i: usize) -> Option<([u8; 8], &'a [u8])> {
    if i >= parts.len() {
        return None;
    }
    let bytes = parts[i];
    let n = bytes.len() as u64;
    let mut length = [0; 8];
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= 8,
            forall|j: int| 0 <= j < i ==> #[trigger] length@[j] == (n >> (56 - j * 8) as u32) as u8,
        decreases 8 - i
    ))]
    while i < length.len() {
        length[i] = (n >> (56 - i as u32 * 8)) as u8;
        i += 1;
    }
    Some((length, bytes))
}
