verus! {

pub open spec fn workspace_custody_rule(
    claimed: WorkspaceCustody<'_>, observed: WorkspaceCustody<'_>, same: bool,
) -> bool {
    same <==> {
        &&& (claimed.id@, claimed.owner@, claimed.sandbox@, claimed.status@)
            == (observed.id@, observed.owner@, observed.sandbox@, observed.status@)
        &&& (claimed.lease matches Some(held) && observed.lease matches Some(stored)
            && held.0@ == stored.0@ && held.1 == stored.1)
    }
}

/// One claim of the current work holds the Workspace. The claim of a Sandbox is None.
pub open spec fn claim_holds_workspace(claim: Option<WorkspaceCustody<'_>>, observed: WorkspaceCustody<'_>) -> bool {
    claim matches Some(held) && workspace_custody_rule(held, observed, true)
}

pub open spec fn claimed_workspace_rule(
    claims: &[Option<WorkspaceCustody<'_>>], observed: WorkspaceCustody<'_>, held: bool,
) -> bool {
    held <==> exists |i: int| 0 <= i < claims@.len() && claim_holds_workspace(#[trigger] claims@[i], observed)
}

/// One deadline of the list is earlier than another one.
#[verifier::prophetic]
pub open spec fn deadline_before<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    earlier: F, deadlines: &'a [T], left: int, right: int,
) -> bool {
    earlier.ensures((&deadlines@[left], &deadlines@[right]), true)
}

/// The order has one answer for each pair, never holds in both directions, and a third deadline is behind the earlier or before the later one.
#[verifier::prophetic]
pub open spec fn deadline_order_answers<'a, T, F: Fn(&'a T, &'a T) -> bool>(deadlines: &'a [T], earlier: F) -> bool {
    &&& forall |i: int, j: int| 0 <= i < deadlines@.len() && 0 <= j < deadlines@.len()
        ==> crate::rules::answers_one_result_for(earlier, &#[trigger] deadlines@[i], &#[trigger] deadlines@[j])
    &&& forall |i: int, j: int| 0 <= i < deadlines@.len() && 0 <= j < deadlines@.len()
        && #[trigger] deadline_before(earlier, deadlines, i, j) ==> !deadline_before(earlier, deadlines, j, i)
    &&& forall |i: int, j: int, k: int| 0 <= i < deadlines@.len() && 0 <= j < deadlines@.len() && 0 <= k < deadlines@.len()
        && #[trigger] deadline_before(earlier, deadlines, i, j) && !(#[trigger] deadline_before(earlier, deadlines, k, j))
        ==> deadline_before(earlier, deadlines, i, k)
}

/// No deadline of the list is earlier than this one, and it is earlier than every one that stands before it.
#[verifier::prophetic]
pub open spec fn deadline_leads<'a, T, F: Fn(&'a T, &'a T) -> bool>(earlier: F, deadlines: &'a [T], at: int) -> bool {
    &&& forall |i: int| 0 <= i < deadlines@.len() ==> !(#[trigger] deadline_before(earlier, deadlines, i, at))
    &&& forall |i: int| 0 <= i < at ==> #[trigger] deadline_before(earlier, deadlines, at, i)
}

#[verifier::prophetic]
pub open spec fn shortest_deadline_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    deadlines: &'a [T], earlier: F, shortest: Option<&'a T>,
) -> bool {
    match shortest {
        None => deadlines@.len() == 0,
        Some(until) => exists |at: int| 0 <= at < deadlines@.len() && *until == #[trigger] deadlines@[at]
            && deadline_leads(earlier, deadlines, at),
    }
}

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

pub open spec fn write_retry_rule(attempt: usize, attempts: usize, aborted: bool, retried: bool) -> bool {
    retried <==> aborted && attempt as int + 1 < attempts as int
}

pub open spec fn claim_applies_rule(
    claim: ClaimedRow<'_>, collection: ClaimedCollection, id: &str, applies: bool,
) -> bool {
    applies <==> {
        ||| (claim matches ClaimedRow::Sandbox(row) && collection is Sandboxes && id@ == row@)
        ||| (claim matches ClaimedRow::Workspace(row) && collection is Workspaces && id@ == row@)
    }
}

pub open spec fn claimed_collection_rule(name: &str, collection: Option<ClaimedCollection>) -> bool {
    &&& (collection == Some(ClaimedCollection::Sandboxes) <==> name@ == "sandboxes"@)
    &&& (collection == Some(ClaimedCollection::Workspaces) <==> name@ == "workspaces"@ && name@ != "sandboxes"@)
}

pub open spec fn collection_claim_rule(
    claim: ClaimedRow<'_>, collection: Option<ClaimedCollection>, row: Option<&str>,
) -> bool {
    &&& (collection is None ==> row is None)
    &&& (claim matches ClaimedRow::Sandbox(id) ==> (row is Some <==> collection == Some(ClaimedCollection::Sandboxes)) && (row is Some ==> row == Some(id)))
    &&& (claim matches ClaimedRow::Workspace(id) ==> (row is Some <==> collection == Some(ClaimedCollection::Workspaces)) && (row is Some ==> row == Some(id)))
}

pub open spec fn folded_fence_rule(
    claims: usize, first: Option<ClaimedRow<'_>>, sandbox: &str, folded: bool,
) -> bool {
    folded <==> match first {
        Some(ClaimedRow::Sandbox(row)) => claims == 1 && sandbox@ == row@,
        _ => false,
    }
}

pub open spec fn domain_report_rule<S, D>(failure: FenceFailure<S, D>, unavailable: S, reported: S) -> bool {
    match failure {
        FenceFailure::Domain(error) => reported == error,
        FenceFailure::Driver(_) => reported == unavailable,
    }
}

/// The Workspace is compared only under exactly one claim with a captured parent. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn renewed_claim_answers<'a, T, P, F: Fn(&'a T, &'a T) -> bool>(
    renewal: &RenewalClaim<'a, T, P>, equal: F,
) -> bool {
    match (renewal.claimed, renewal.parent) {
        (Some(claimed), Some(_)) => renewal.claims == 1 ==> crate::rules::answers_one_result_for(equal, claimed, renewal.renewed),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn covered_renewal_rule<'a, T, P, F: Fn(&'a T, &'a T) -> bool>(
    renewal: &RenewalClaim<'a, T, P>, equal: F, covered: bool,
) -> bool {
    match (renewal.claimed, renewal.parent) {
        (Some(claimed), Some(_)) => if renewal.claims == 1 {
            equal.ensures((claimed, renewal.renewed), covered)
        } else {
            !covered
        },
        _ => !covered,
    }
}

}
