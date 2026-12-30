//! Decisions on the existing ordinary and numbered Workspace renewal evidence.

use crate::{memory_write::OrdinaryCustody, writer::numbered_expiry_first};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("renewal_spec.rs");

/// Rule — Allow an ordinary renewal only on the current holder and fence, strictly before expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_renewal_live_result(claimed, current, now, result)))]
pub fn ordinary_renewal_live(
    claimed: OrdinaryCustody<'_>,
    current: OrdinaryCustody<'_>,
    now: &str,
) -> bool {
    claimed.holder == current.holder
        && claimed.fence == current.fence
        && numbered_expiry_first(current.expiry.as_bytes(), now.as_bytes())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryWorkspaceRenewal {
    Ordinary,
    Paired(ActiveOpLease),
    Refused,
}

/// Rule — Keep legacy renewal only when both numbered facts are absent. Otherwise renew the exact member's numbered lease of the current kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_renewal_result(kind, incumbent, holder, now_ms, result)))]
pub fn plan_memory_workspace_renewal(
    kind: Option<MajorOpKind>,
    incumbent: Option<&ActiveOpLease>,
    holder: &str,
    now_ms: i64,
) -> MemoryWorkspaceRenewal {
    match (kind, incumbent) {
        (None, None) => MemoryWorkspaceRenewal::Ordinary,
        (Some(kind), Some(lease)) => {
            let observed = lease.observe();
            if observed.kind as u8 != kind as u8 || observed.owner != holder {
                return MemoryWorkspaceRenewal::Refused;
            }
            match lease.renew(now_ms) {
                Some(renewed) => MemoryWorkspaceRenewal::Paired(renewed),
                None => MemoryWorkspaceRenewal::Refused,
            }
        }
        _ => MemoryWorkspaceRenewal::Refused,
    }
}

/// Rule — Represent the parsed UTC seconds as a nonnegative signed millisecond timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_renewal_ms_result(seconds, result)))]
pub fn workspace_renewal_ms(seconds: Option<u64>) -> Option<i64> {
    let seconds = seconds?;
    if seconds > i64::MAX as u64 / 1_000 {
        return None;
    }
    Some(seconds as i64 * 1_000)
}
