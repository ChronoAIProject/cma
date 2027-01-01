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
