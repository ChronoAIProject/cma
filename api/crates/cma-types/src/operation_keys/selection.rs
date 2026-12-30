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
    // Peel off the low octet at each step, then send the digits high to low.
    let (b7, n) = ((n % 256) as u8, n / 256);
    let (b6, n) = ((n % 256) as u8, n / 256);
    let (b5, n) = ((n % 256) as u8, n / 256);
    let (b4, n) = ((n % 256) as u8, n / 256);
    let (b3, n) = ((n % 256) as u8, n / 256);
    let (b2, n) = ((n % 256) as u8, n / 256);
    let (b1, n) = ((n % 256) as u8, n / 256);
    let length = [n as u8, b1, b2, b3, b4, b5, b6, b7];
    Some((length, bytes))
}
