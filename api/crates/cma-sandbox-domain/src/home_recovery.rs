//! Authority of a retained Home before another runtime uses it.

use crate::lease::MajorOpKind;
use crate::OpExecPhase;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_recovery_spec.rs");

/// Rule — A pause notice is absent, or it has some text, at most 512 bytes and no control character.
// The byte slice supplies Verus with a length that fits in usize.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures resume_notice_rule(notice, valid)))]
pub fn resume_notice_valid(notice: Option<&str>) -> bool {
    match notice {
        Some(notice) => {
            nonblank(notice)
                && notice.as_bytes().len() <= 512
                && !notice.chars().any(
                    #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == control_character(c)))]
                    |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
                )
        }
        None => true,
    }
}

/// Rule — A retained Home names its present attachment and a source generation from one to the highest reserved one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures home_recovery_rule(recorded, attached, source_generation, high_water, notice, valid)
))]
pub fn home_recovery_valid(
    recorded: &str,
    attached: Option<&str>,
    source_generation: u64,
    high_water: u64,
    notice: Option<&str>,
) -> bool {
    match attached {
        Some(attached) => {
            recorded == attached
                && source_generation > 0
                && source_generation <= high_water
                && resume_notice_valid(notice)
        }
        None => false,
    }
}

/// Rule — The current runtime is the retained one. A suspended runtime counts only without it.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures retained_runtime_rule(current, suspended, retained)))]
pub fn retained_runtime<T>(current: Option<T>, suspended: Option<T>) -> Option<T> {
    match current {
        Some(current) => Some(current),
        None => suspended,
    }
}

/// Rule — Only the executing Revive that the Sandbox still holds may use the Home that it recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires
        lease.0 matches Some(stored) ==> same_lease.requires((stored, lease.1)),
        home.0 matches Some(stored) ==> same_home.requires((stored, home.1)),
    ensures revive_home_rule(kind, phase, lease, home, same_lease, same_home, held)
))]
pub fn revive_holds_home<L, H>(
    kind: MajorOpKind,
    phase: OpExecPhase,
    lease: (Option<L>, L),
    home: (Option<H>, H),
    same_lease: impl FnOnce(L, L) -> bool,
    same_home: impl FnOnce(H, H) -> bool,
) -> bool {
    if !matches!(kind, MajorOpKind::ReviveSandbox) || !matches!(phase, OpExecPhase::Executing) {
        return false;
    }
    match (lease.0, home.0) {
        (Some(held), Some(recorded)) => same_lease(held, lease.1) && same_home(recorded, home.1),
        _ => false,
    }
}
