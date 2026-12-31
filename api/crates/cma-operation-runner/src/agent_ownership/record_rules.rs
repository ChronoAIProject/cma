//! Exact identity decisions at the ownership record boundary.

use cma_sandbox_domain::ownership::PROTOCOL_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerRecordRefusal {
    InvalidIdentity,
    IncompatibleProtocol,
}

/// Rule — A stored owner must name an instance and have a positive epoch. An invalid identity takes precedence over protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_owner_identity_result(instance, epoch, protocol, result)))]
pub fn stored_owner_identity(
    instance: &str,
    epoch: u64,
    protocol: u32,
) -> Result<(), OwnerRecordRefusal> {
    if epoch == 0 || instance.is_empty() {
        Err(OwnerRecordRefusal::InvalidIdentity)
    } else if protocol != PROTOCOL_VERSION {
        Err(OwnerRecordRefusal::IncompatibleProtocol)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerFenceRefusal {
    IncompatibleProtocol,
    Stale,
    EpochOutOfRange,
}

/// Rule — Fence the supplied positive BSON-signed epoch only on the current protocol. Protocol refusal precedes epoch refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_fence_epoch_result(protocol, epoch, result)))]
pub fn owner_fence_epoch(protocol: u32, epoch: u64) -> Result<i64, OwnerFenceRefusal> {
    if protocol != PROTOCOL_VERSION {
        Err(OwnerFenceRefusal::IncompatibleProtocol)
    } else if epoch == 0 {
        Err(OwnerFenceRefusal::Stale)
    } else if epoch > i64::MAX as u64 {
        Err(OwnerFenceRefusal::EpochOutOfRange)
    } else {
        Ok(epoch as i64)
    }
}

/// The observed receiver diagnostics setting, including a failed text conversion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverDiagnosticsSetting<'a> {
    Absent,
    Text(&'a str),
    NonUnicode,
}

/// Whether the receiver can persist ownership diagnostics.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverDiagnosticsMode {
    Disabled,
    Enabled,
    Invalid,
}

/// Rule — Enable diagnostics only on explicit true. Absence or explicit false disables it.
#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures receiver_diagnostics_setting_result(setting, mode)))]
pub fn receiver_diagnostics_mode(setting: ReceiverDiagnosticsSetting<'_>) -> ReceiverDiagnosticsMode {
    match setting {
        ReceiverDiagnosticsSetting::Absent => ReceiverDiagnosticsMode::Disabled,
        ReceiverDiagnosticsSetting::Text(text) if text == "false" => ReceiverDiagnosticsMode::Disabled,
        ReceiverDiagnosticsSetting::Text(text) if text == "true" => ReceiverDiagnosticsMode::Enabled,
        ReceiverDiagnosticsSetting::Text(_) | ReceiverDiagnosticsSetting::NonUnicode => ReceiverDiagnosticsMode::Invalid,
    }
}

/// Rule — A member instance identity occupies between one and 128 UTF-8 bytes inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_instance_result(instance, result)))]
pub fn member_instance_valid(instance: &[u8]) -> bool {
    !instance.is_empty() && instance.len() <= 128
}

/// The unmodified parsed URL fields and raw byte count of a member's relay address.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberRelay<'a> {
    pub address_bytes: usize,
    pub scheme: &'a str,
    pub has_host: bool,
    pub username: &'a str,
    pub has_password: bool,
    pub has_query: bool,
    pub has_fragment: bool,
    pub path: &'a str,
}

/// Rule — Membership requires a bounded HTTP(S) root relay with a host, no extra URL components and positive capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_relay_result(relay, capacity, result)))]
pub fn member_relay_valid(relay: MemberRelay<'_>, capacity: u32) -> bool {
    relay.address_bytes <= 2_048
        && (relay.scheme == "http" || relay.scheme == "https")
        && relay.has_host
        && relay.username.is_empty()
        && !relay.has_password
        && !relay.has_query
        && !relay.has_fragment
        && relay.path == "/"
        && capacity != 0
}
