//! Owner quota records shared by admission and the platform settings service.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("quota_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SandboxQuotaOverride {
    pub revision: u64,
    pub limit: Option<u16>,
}

impl SandboxQuotaOverride {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_quota_rule(self, default, public_limit, result)))]
    pub fn effective_limit(self, default: u16, public_limit: Option<u16>) -> u16 {
        effective_quota(default, self.limit, public_limit)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_rule(default, override_limit, public_limit, result)))]
pub fn effective_quota(
    default: u16,
    override_limit: Option<u16>,
    public_limit: Option<u16>,
) -> u16 {
    let configured = override_limit.unwrap_or(default);
    match public_limit {
        Some(ceiling) if ceiling < configured => ceiling,
        _ => configured,
    }
}
