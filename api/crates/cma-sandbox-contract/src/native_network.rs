//! Qualify the native template network evidence without provider-specific types.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_network_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePort<'a> {
    Missing,
    Number(i32),
    Named(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NativeNetworkRange<'a> {
    pub raw: &'a str,
    pub rendered: &'a str,
    pub family_bits: u8,
    pub address: u128,
    pub first: u128,
    pub last: u128,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum NativeNetworkCheck<'a> {
    RuleWidths(Option<usize>, Option<usize>),
    PeerSelectors(bool, bool),
    Block(NativeNetworkRange<'a>, Option<usize>),
    Exclusion(NativeNetworkRange<'a>, NativeNetworkRange<'a>),
    Port {
        protocol: Option<&'a str>,
        start: NativePort<'a>,
        end: Option<i32>,
    },
}

/// Rule — The encoded template may use at most 64 KiB, including the complete last write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_network_bytes_result(used, added, result)))]
pub fn native_network_bytes(used: usize, added: usize) -> (usize, bool) {
    let total = used.saturating_add(added);
    (total, total <= 65_536)
}

/// Rule — Preserve the retained network limits, selector exclusivity, canonical ranges, strict exclusion and numeric port grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures native_network_check_result(check, valid)))]
pub fn native_network_check(check: NativeNetworkCheck<'_>) -> bool {
    match check {
        NativeNetworkCheck::RuleWidths(left, right) => {
            !matches!(left, Some(len) if len > 64) && !matches!(right, Some(len) if len > 64)
        }
        NativeNetworkCheck::PeerSelectors(namespace, pod) => !namespace && !pod,
        NativeNetworkCheck::Block(block, excluded) => {
            block.raw == block.rendered
                && block.address == block.first
                && !matches!(excluded, Some(len) if len > 64)
        }
        NativeNetworkCheck::Exclusion(outer, inner) => {
            inner.raw == inner.rendered
                && inner.address == inner.first
                && outer.family_bits == inner.family_bits
                && outer.first <= inner.first
                && inner.last <= outer.last
                && (outer.first != inner.first || outer.last != inner.last)
        }
        NativeNetworkCheck::Port {
            protocol,
            start,
            end,
        } => {
            if matches!(protocol, Some(protocol) if protocol != "TCP" && protocol != "UDP" && protocol != "SCTP")
            {
                return false;
            }
            match (start, end) {
                (NativePort::Missing, None) => true,
                (NativePort::Number(start), None) => 1 <= start && start <= 65535,
                (NativePort::Number(start), Some(end)) => {
                    1 <= start && start <= end && end <= 65535
                }
                _ => false,
            }
        }
    }
}
