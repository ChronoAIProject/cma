use serde::{Deserialize, Serialize};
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
