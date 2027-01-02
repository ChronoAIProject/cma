//! Retain the original owner quota codec, revision fence, and public override.

use cma_platform::platform_service::SandboxQuotaOverride;
use cma_platform::rules::MAX_OWNER_QUOTA_REVISION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_owner_quota_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerQuotaLimitField {
    Cleared,
    Integer(i32),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerQuotaField {
    Missing,
    Invalid,
    Present { fields: usize, revision: Option<i64>, limit: OwnerQuotaLimitField },
}

#[cfg_attr(verus_keep_ghost, verus_spec(quota => ensures sandbox_owner_quota_decode_rule(field, quota)))]
pub fn sandbox_owner_quota_decode(field: OwnerQuotaField) -> Option<SandboxQuotaOverride> {
    let (fields, revision, limit) = match field {
        OwnerQuotaField::Missing => return Some(SandboxQuotaOverride { revision: 0, limit: None }),
        OwnerQuotaField::Invalid => return None,
        OwnerQuotaField::Present { fields, revision: Some(revision), limit } => (fields, revision, limit),
        OwnerQuotaField::Present { revision: None, .. } => return None,
    };
    if fields != 2 || revision < 1 || revision > MAX_OWNER_QUOTA_REVISION as i64 {
        return None;
    }
    let limit = match limit {
        OwnerQuotaLimitField::Cleared => None,
        OwnerQuotaLimitField::Integer(value) if 0 <= value && value <= u16::MAX as i32 => Some(value as u16),
        OwnerQuotaLimitField::Integer(_) | OwnerQuotaLimitField::Invalid => return None,
    };
    Some(SandboxQuotaOverride { revision: revision as u64, limit })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerQuotaWrite {
    Conflict { actual: u64 },
    Exhausted,
    First { revision: u64 },
    Existing { old_revision: i64, revision: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures sandbox_owner_quota_write_rule(actual, expected, write)))]
pub fn sandbox_owner_quota_write(actual: u64, expected: u64) -> OwnerQuotaWrite {
    if actual != expected {
        OwnerQuotaWrite::Conflict { actual }
    } else if expected >= MAX_OWNER_QUOTA_REVISION {
        OwnerQuotaWrite::Exhausted
    } else if expected == 0 {
        OwnerQuotaWrite::First { revision: 1 }
    } else {
        OwnerQuotaWrite::Existing { old_revision: expected as i64, revision: expected + 1 }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures sandbox_owner_quota_read_cohort_rule(limit, read)))]
pub fn sandbox_owner_quota_read_cohort(limit: Option<u16>) -> bool {
    limit.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_owner_quota_public_limit_rule(limit, public, result)))]
pub fn sandbox_owner_quota_public_limit(limit: Option<u16>, public: bool) -> Option<u16> {
    if public { limit } else { None }
}
