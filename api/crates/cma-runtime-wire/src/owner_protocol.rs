use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_owner_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OWNER_PROTOCOL_VERSION: u32 = 1;
pub const OWNER_HEADER: &str = "x-cma-manager-ownership";
/// Starts at the receiver before the manager's subsequent 15-second Mongo
/// renewal. Retained receivers advertising the old 20-second lease are refused.
pub const RECEIVER_LEASE_MS: u64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerChallenge {
    pub protocol: u32,
    pub nonce: String,
    pub valid_for_ms: u64,
}
pub const SANDBOX_OWNER_HEADER: &str = "x-cma-sandbox-ownership";
pub const SANDBOX_OWNER_CHALLENGE_PATH: &str = "/runtime/manager-ownership/challenge";
pub const SANDBOX_OWNER_CONFIRM_PATH: &str = "/runtime/manager-ownership/confirm";
pub const SANDBOX_OWNER_WATERMARK_PATH: &str = "/runtime/manager-ownership/watermark";
pub const SANDBOX_OWNER_REVOKE_PATH: &str = "/runtime/manager-ownership/revoke";
pub const SANDBOX_RECEIVER_LEASE_MS: u64 = 1_000;

/// Borrowed values from a Sandbox transport owner token.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SandboxOwnerToken<'a> {
    pub protocol: u32,
    pub member: &'a str,
    pub epoch: u64,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

/// Rule — Check the Sandbox transport owner protocol and every identity field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_owner_token_result(token, result)))]
pub fn valid_sandbox_owner_token(token: SandboxOwnerToken<'_>) -> bool {
    token.protocol == OWNER_PROTOCOL_VERSION
        && token.epoch != 0
        && token.generation != 0
        && crate::valid_home_identity(token.home)
        && crate::bounded_text::valid_owner_text(token.sandbox, 256)
        && crate::bounded_text::valid_owner_text(token.boot, 128)
        && crate::bounded_text::valid_owner_text(token.member, 128)
}
