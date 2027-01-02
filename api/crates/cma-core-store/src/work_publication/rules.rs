//! Decide which claims constrain an ordinary write, when it is retried and when one write carries the fence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The row that one work authority claimed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ClaimedRow<'a> {
    Sandbox(&'a str),
    Workspace(&'a str),
}

/// The collection that one selector reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimedCollection {
    Sandboxes,
    Workspaces,
}

/// What a worker captured about one Workspace. The lease is its holder and fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceCustody<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub status: &'a str,
    pub lease: Option<(&'a str, u64)>,
}

// Rule — A Workspace write is under the claim when identity, owner, Sandbox, status and the held lease are the claimed ones.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures workspace_custody_rule(claimed, observed, same)))]
pub fn workspace_custody_is_claimed(
    claimed: WorkspaceCustody<'_>,
    observed: WorkspaceCustody<'_>,
) -> bool {
    let lease = match (claimed.lease, observed.lease) {
        (Some((holder, fence)), Some((other, observed_fence))) => {
            holder == other && fence == observed_fence
        }
        _ => false,
    };
    lease
        && claimed.id == observed.id
        && claimed.owner == observed.owner
        && claimed.sandbox == observed.sandbox
        && claimed.status == observed.status
}

// Rule — A Workspace write is under the work when any of its claims, at whatever place, holds this Workspace. The claim of a Sandbox is None.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures claimed_workspace_rule(claims, observed, held)))]
pub fn any_claim_holds_workspace(
    claims: &[Option<WorkspaceCustody<'_>>],
    observed: WorkspaceCustody<'_>,
) -> bool {
    let mut held = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= claims.len(),
            held == exists |i: int| 0 <= i < index && claim_holds_workspace(#[trigger] claims@[i], observed),
        decreases claims.len() - index,
    ))]
    while index < claims.len() {
        let here = match claims[index] {
            Some(claimed) => workspace_custody_is_claimed(claimed, observed),
            None => false,
        };
        held = held || here;
        index += 1;
    }
    held
}

// Rule — The shortest deadline of all claims bounds a write, the first one among equals. Without a claim there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(shortest =>
    requires deadline_order_answers(deadlines, earlier),
    ensures shortest_deadline_rule(deadlines, earlier, shortest),
))]
pub fn shortest_deadline<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    deadlines: &'a [T],
    earlier: F,
) -> Option<&'a T> {
    let count = deadlines.len();
    if count == 0 {
        return None;
    }
    let mut shortest = 0;
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant count == deadlines.len(), shortest < index <= count, deadline_order_answers(deadlines, earlier),
            forall |i: int| 0 <= i < index ==> !(#[trigger] deadline_before(earlier, deadlines, i, shortest as int)),
            forall |i: int| 0 <= i < shortest ==> #[trigger] deadline_before(earlier, deadlines, shortest as int, i),
        decreases count - index,
    ))]
    while index < count {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let (left, right) = (&deadlines@[index as int], &deadlines@[shortest as int]);
            assert(crate::rules::answers_one_result_for(earlier, left, right));
        }
        let sooner = earlier(&deadlines[index], &deadlines[shortest]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn the_shorter_deadline_leads<'a, T, F: Fn(&'a T, &'a T) -> bool>(
                earlier: F, deadlines: &'a [T], shortest: int, index: int, sooner: bool,
            )
                requires
                    0 <= shortest < index < deadlines@.len(),
                    deadline_order_answers(deadlines, earlier),
                    earlier.ensures((&deadlines@[index], &deadlines@[shortest]), sooner),
                    forall |i: int| 0 <= i < index ==> !(#[trigger] deadline_before(earlier, deadlines, i, shortest)),
                    forall |i: int| 0 <= i < shortest ==> #[trigger] deadline_before(earlier, deadlines, shortest, i),
                ensures
                    sooner ==> forall |i: int| 0 <= i <= index ==> !(#[trigger] deadline_before(earlier, deadlines, i, index)),
                    sooner ==> forall |i: int| 0 <= i < index ==> #[trigger] deadline_before(earlier, deadlines, index, i),
                    !sooner ==> forall |i: int| 0 <= i <= index ==> !(#[trigger] deadline_before(earlier, deadlines, i, shortest)),
            {
                assert(crate::rules::answers_one_result_for(earlier, &deadlines@[index], &deadlines@[shortest]));
                assert(sooner == deadline_before(earlier, deadlines, index, shortest));
                if sooner {
                    assert forall |i: int| 0 <= i < index implies #[trigger] deadline_before(earlier, deadlines, index, i) by {
                        assert(!deadline_before(earlier, deadlines, i, shortest));
                    }
                    assert forall |i: int| 0 <= i <= index implies !(#[trigger] deadline_before(earlier, deadlines, i, index)) by {
                        if i < index {
                            assert(deadline_before(earlier, deadlines, index, i));
                        }
                    }
                }
            }

            the_shorter_deadline_leads(earlier, deadlines, shortest as int, index as int, sooner);
        }
        if sooner {
            shortest = index;
        }
        index += 1;
    }
    Some(&deadlines[shortest])
}

// Rule — Only a write that MongoDB aborted is retried, and never after the last attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(retried => ensures write_retry_rule(attempt, attempts, aborted, retried)))]
pub fn write_is_retried(attempt: usize, attempts: usize, aborted: bool) -> bool {
    aborted && attempts > 0 && attempt < attempts - 1
}

// Rule — A claim constrains a selector of its own collection for its own row only.
#[cfg_attr(verus_keep_ghost, verus_spec(applies => ensures claim_applies_rule(claim, collection, id, applies)))]
pub fn claim_applies(claim: ClaimedRow<'_>, collection: ClaimedCollection, id: &str) -> bool {
    match (claim, collection) {
        (ClaimedRow::Sandbox(row), ClaimedCollection::Sandboxes) => row == id,
        (ClaimedRow::Workspace(row), ClaimedCollection::Workspaces) => row == id,
        _ => false,
    }
}

// Rule — Only the Sandbox and the Workspace collection hold claimed rows.
#[cfg_attr(verus_keep_ghost, verus_spec(collection => ensures claimed_collection_rule(name, collection)))]
pub fn claimed_collection(name: &str) -> Option<ClaimedCollection> {
    if name == "sandboxes" {
        Some(ClaimedCollection::Sandboxes)
    } else if name == "workspaces" {
        Some(ClaimedCollection::Workspaces)
    } else {
        None
    }
}

// Rule — In a generic write of a claimed collection, the claim binds its own row and leaves every other row free.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures collection_claim_rule(claim, collection, row)))]
pub fn collection_claim<'a>(
    claim: ClaimedRow<'a>,
    collection: Option<ClaimedCollection>,
) -> Option<&'a str> {
    match (claim, collection) {
        (ClaimedRow::Sandbox(row), Some(ClaimedCollection::Sandboxes)) => Some(row),
        (ClaimedRow::Workspace(row), Some(ClaimedCollection::Workspaces)) => Some(row),
        _ => None,
    }
}

// Rule — One write can carry the fence only when the work claims exactly this one Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(folded => ensures folded_fence_rule(claims, first, sandbox, folded)))]
pub fn sandbox_write_carries_the_fence(
    claims: usize,
    first: Option<ClaimedRow<'_>>,
    sandbox: &str,
) -> bool {
    match first {
        Some(ClaimedRow::Sandbox(row)) => claims == 1 && row == sandbox,
        _ => false,
    }
}

/// A refusal of the store, or a driver failure whose labels the transaction root still needs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum FenceFailure<S, D> {
    Domain(S),
    Driver(D),
}

// Rule — A refusal of the store is reported unchanged. Of a driver failure only the supplied unavailable result is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(reported => ensures domain_report_rule(failure, unavailable, reported)))]
pub fn domain_report<S, D>(failure: FenceFailure<S, D>, unavailable: S) -> S {
    match failure {
        FenceFailure::Domain(error) => error,
        FenceFailure::Driver(_) => unavailable,
    }
}

/// The claims of the current work and the renewal that wants to reuse their parent fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RenewalClaim<'a, T, P> {
    pub claims: usize,
    /// The Workspace that the first claim holds.
    pub claimed: Option<&'a T>,
    /// The parent captured with the first claim.
    pub parent: Option<&'a P>,
    pub renewed: &'a T,
}

// Rule — A renewal reuses the parent fence only under exactly one claim, of the renewed Workspace itself, with a captured parent.
#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    requires renewed_claim_answers(renewal, equal),
    ensures covered_renewal_rule(renewal, equal, covered),
))]
pub fn renewal_is_covered<'a, T, P, F: Fn(&'a T, &'a T) -> bool>(
    renewal: &RenewalClaim<'a, T, P>,
    equal: F,
) -> bool {
    match (renewal.claimed, renewal.parent) {
        (Some(claimed), Some(_)) => renewal.claims == 1 && equal(claimed, renewal.renewed),
        _ => false,
    }
}
