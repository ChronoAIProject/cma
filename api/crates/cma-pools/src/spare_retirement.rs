//! Which prepared spares may go, in which order, and when a lost write is tried again.

use crate::text_order::text_after;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("spare_retirement_spec.rs");

/// What the stored record of one spare shows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredSpare<'a> {
    pub id: Option<&'a str>,
    pub state: Option<&'a str>,
    pub owned: bool,
    pub payload_state: Option<&'a str>,
    pub revision: Option<i64>,
    pub payload_revision: Option<i64>,
    pub lease_until: Option<&'a str>,
    /// Whether `lease_until` is a time that the service can read.
    pub lease_is_time: bool,
}

/// The revision at which a spare may be retired.
/// Rule — Retire a spare only when it is ready in both records at one revision, has no owner and its lease has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirable_spare_rule(spare, at, result),
))]
pub fn retirable_spare(spare: &StoredSpare<'_>, at: &str) -> Option<i64> {
    if !matches!(spare.state, Some(state) if state == "ready")
        || spare.owned
        || !matches!(spare.payload_state, Some(state) if state == "ready")
    {
        return None;
    }
    let revision = spare.revision?;
    if !matches!(spare.payload_revision, Some(payload) if payload == revision) {
        return None;
    }
    let lease_until = spare.lease_until?;
    if !spare.lease_is_time || text_after(lease_until, at) {
        return None;
    }
    Some(revision)
}

/// One spare that goes, and its place in the rows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetiringSpare<'a> {
    pub id: &'a str,
    pub position: usize,
    pub revision: i64,
}

/// Every spare that goes, for rows that start with the spares to keep.
/// Rule — Keep the first `kept` rows. Of the others name every spare that may go once, from the last row to the first, and no other.
#[cfg_attr(verus_keep_ghost, verus_spec(chosen =>
    ensures retiring_spares_rule(spares@, kept as int, at, chosen@),
))]
pub fn retiring_spares<'a>(
    spares: &[StoredSpare<'a>],
    kept: usize,
    at: &str,
) -> Vec<RetiringSpare<'a>> {
    let mut chosen = Vec::new();
    let mut end = spares.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= spares.len(),
            kept <= end || end == spares.len(),
            retiring_spares_rule(spares@, end as int, at, chosen@),
        decreases end,
    ))]
    while end > kept {
        end -= 1;
        let spare = &spares[end];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost later = chosen@; }
        if let (Some(id), Some(revision)) = (spare.id, retirable_spare(spare, at)) {
            chosen.push(RetiringSpare {
                id,
                position: end,
                revision,
            });
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |row: int| #![trigger spares@[row]] end as int <= row < spares@.len()
                && spare_may_go(&spares@[row], at) && (row == end as int || names_row(later, row))
                implies names_row(chosen@, row) by {
                if row == end as int {
                    assert(chosen@[chosen@.len() - 1].position as int == row);
                } else {
                    let place = choose |place: int| 0 <= place < later.len()
                        && (#[trigger] later[place]).position as int == row;
                    assert(chosen@[place] == later[place]);
                }
            };
        }
    }
    chosen
}

/// How often one retirement of spares is tried.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SPARE_RETIREMENT_ATTEMPTS: usize = 8;

/// Whether a failed attempt is followed by another one that counts the rows again.
/// Rule — Count again only after the conflict of a lost write, and only while an attempt is left. No other conflict and no other failure counts again.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures recount_spares_rule(attempt, conflict, result),
))]
pub fn recount_spares(attempt: usize, conflict: Option<&str>) -> bool {
    let lost_write = matches!(conflict, Some(reason) if reason == "surplus_cas_lost");
    lost_write && attempt < SPARE_RETIREMENT_ATTEMPTS - 1
}
