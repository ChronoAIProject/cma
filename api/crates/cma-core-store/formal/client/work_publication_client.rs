use cma_core_store::work_publication::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_the_claimed_custody_is_covered(claimed: WorkspaceCustody<'_>, holder: &str, other: &str, fence: u64) {
        let held = WorkspaceCustody { lease: Some((holder, fence)), ..claimed };
        let same = workspace_custody_is_claimed(held, held);
        let moved = workspace_custody_is_claimed(held, WorkspaceCustody { owner: other, ..held });
        let taken = workspace_custody_is_claimed(held, WorkspaceCustody { lease: Some((other, fence)), ..held });
        let released = workspace_custody_is_claimed(held, WorkspaceCustody { lease: None, ..held });
        assert(same && !released && (moved <==> other@ == claimed.owner@) && (taken <==> other@ == holder@)); // checks workspace_custody_rule as work-publication-custody with work_publication_client::only_the_claimed_custody_is_covered in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    pub fn any_claim_of_the_work_holds_the_workspace(held: WorkspaceCustody<'_>, holder: &str, other: &str, fence: u64)
        requires other@ != held.owner@,
    {
        let held = WorkspaceCustody { lease: Some((holder, fence)), ..held };
        let foreign = WorkspaceCustody { owner: other, ..held };
        let none: &[Option<WorkspaceCustody<'_>>] = &[];
        let one: &[Option<WorkspaceCustody<'_>>] = &[Some(held)];
        let first: &[Option<WorkspaceCustody<'_>>] = &[Some(held), None, Some(foreign)];
        let last: &[Option<WorkspaceCustody<'_>>] = &[None, Some(foreign), Some(held)];
        let others: &[Option<WorkspaceCustody<'_>>] = &[Some(foreign), None];
        let (empty, single) = (any_claim_holds_workspace(none, held), any_claim_holds_workspace(one, held));
        let (leading, closing) = (any_claim_holds_workspace(first, held), any_claim_holds_workspace(last, held));
        let free = any_claim_holds_workspace(others, held);
        assert(claim_holds_workspace(one@[0], held) && claim_holds_workspace(first@[0], held) && claim_holds_workspace(last@[2], held));
        assert(!empty && single && leading && closing && !free); // checks claimed_workspace_rule as work-publication-any-claim with work_publication_client::any_claim_of_the_work_holds_the_workspace in work_publication::every_claim_of_nested_work_bounds_a_workspace_write
    }

    fn is_earlier(left: &u64, right: &u64) -> (sooner: bool)
        ensures sooner == (*left < *right),
    {
        *left < *right
    }

    pub fn the_shortest_of_all_deadlines_bounds_the_write(until: u64)
        requires 2 <= until < u64::MAX,
    {
        let none: &[u64] = &[];
        let one: &[u64] = &[until];
        let first: &[u64] = &[until - 1, until, until + 1];
        let middle: &[u64] = &[until, until - 1, until + 1];
        let last: &[u64] = &[until + 1, until, until - 1];
        let (empty, single) = (shortest_deadline(none, is_earlier), shortest_deadline(one, is_earlier));
        let (leading, inner) = (shortest_deadline(first, is_earlier), shortest_deadline(middle, is_earlier));
        let closing = shortest_deadline(last, is_earlier);
        proof {
            assert(deadline_before(is_earlier, first, 0, 1) && deadline_before(is_earlier, first, 0, 2) && deadline_before(is_earlier, middle, 1, 0) && deadline_before(is_earlier, middle, 1, 2));
            assert(deadline_before(is_earlier, last, 2, 0) && deadline_before(is_earlier, last, 2, 1));
        }
        assert(empty is None && single == Some(&until) && *leading->Some_0 == until - 1 && *inner->Some_0 == until - 1 && *closing->Some_0 == until - 1); // checks shortest_deadline_rule as work-publication-deadline with work_publication_client::the_shortest_of_all_deadlines_bounds_the_write in work_publication::every_claim_of_nested_work_bounds_a_workspace_write
    }

    /// The same list has one shortest deadline.
    proof fn a_list_has_one_shortest_deadline<'a, T, F: Fn(&'a T, &'a T) -> bool>(
        deadlines: &'a [T], earlier: F, one: Option<&'a T>, other: Option<&'a T>,
    )
        requires
            deadline_order_answers(deadlines, earlier),
            shortest_deadline_rule(deadlines, earlier, one),
            shortest_deadline_rule(deadlines, earlier, other),
        ensures
            one == other,
    {
        if one is Some && other is Some {
            let first = choose |at: int| 0 <= at < deadlines@.len() && *one->Some_0 == #[trigger] deadlines@[at] && deadline_leads(earlier, deadlines, at);
            let second = choose |at: int| 0 <= at < deadlines@.len() && *other->Some_0 == #[trigger] deadlines@[at] && deadline_leads(earlier, deadlines, at);
            if first < second {
                assert(deadline_before(earlier, deadlines, second, first));
            } else if second < first {
                assert(deadline_before(earlier, deadlines, first, second));
            }
        }
    }

    pub fn the_last_attempt_is_not_retried(attempt: usize) {
        let first = write_is_retried(0, 5, true);
        let last = write_is_retried(4, 5, true);
        let unknown = write_is_retried(0, 5, false);
        let none = write_is_retried(attempt, 0, true);
        assert(first && !last && !unknown && !none); // checks write_retry_rule as work-publication-retry with work_publication_client::the_last_attempt_is_not_retried in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    pub fn a_claim_binds_its_own_row(row: &str, id: &str) {
        let sandbox = claim_applies(ClaimedRow::Sandbox(row), ClaimedCollection::Sandboxes, id);
        let workspace = claim_applies(ClaimedRow::Workspace(row), ClaimedCollection::Workspaces, id);
        let crossed = claim_applies(ClaimedRow::Workspace(row), ClaimedCollection::Sandboxes, row);
        assert((sandbox <==> row@ == id@) && (workspace <==> row@ == id@) && !crossed); // checks claim_applies_rule as work-publication-claim with work_publication_client::a_claim_binds_its_own_row in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    pub fn other_collections_hold_no_claims() {
        proof { reveal_strlit("sandboxes"); reveal_strlit("workspaces"); reveal_strlit("agents"); }
        let sandboxes = claimed_collection("sandboxes");
        let workspaces = claimed_collection("workspaces");
        let agents = claimed_collection("agents");
        proof { assert("workspaces"@.len() == 10 && "sandboxes"@.len() == 9 && "agents"@.len() == 6); }
        assert(sandboxes == Some(ClaimedCollection::Sandboxes) && workspaces == Some(ClaimedCollection::Workspaces) && agents != Some(ClaimedCollection::Sandboxes) && agents != Some(ClaimedCollection::Workspaces)); // checks claimed_collection_rule as work-publication-collection with work_publication_client::other_collections_hold_no_claims in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    pub fn a_generic_write_binds_the_claimed_row(row: &str) {
        let own = collection_claim(ClaimedRow::Workspace(row), Some(ClaimedCollection::Workspaces));
        let crossed = collection_claim(ClaimedRow::Workspace(row), Some(ClaimedCollection::Sandboxes));
        let free = collection_claim(ClaimedRow::Sandbox(row), None);
        assert(own == Some(row) && crossed is None && free is None); // checks collection_claim_rule as work-publication-generic with work_publication_client::a_generic_write_binds_the_claimed_row in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    pub fn only_one_sandbox_claim_is_folded(row: &str) {
        let one = sandbox_write_carries_the_fence(1, Some(ClaimedRow::Sandbox(row)), row);
        let nested = sandbox_write_carries_the_fence(2, Some(ClaimedRow::Sandbox(row)), row);
        let workspace = sandbox_write_carries_the_fence(1, Some(ClaimedRow::Workspace(row)), row);
        let none = sandbox_write_carries_the_fence(0, None, row);
        assert(one && !nested && !workspace && !none); // checks folded_fence_rule as work-publication-folded with work_publication_client::only_one_sandbox_claim_is_folded in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    pub fn only_a_store_refusal_is_reported_as_it_is(refusal: u64, unavailable: u64) {
        let kept = domain_report(FenceFailure::<u64, bool>::Domain(refusal), unavailable);
        let hidden = domain_report(FenceFailure::<u64, bool>::Driver(true), unavailable);
        assert(kept == refusal && hidden == unavailable); // checks domain_report_rule as work-publication-report with work_publication_client::only_a_store_refusal_is_reported_as_it_is in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    pub struct Row {
        pub id: u64,
        pub revision: u64,
    }

    fn same_row(left: &Row, right: &Row) -> (same: bool)
        ensures same == (left.id == right.id && left.revision == right.revision),
    {
        left.id == right.id && left.revision == right.revision
    }

    pub fn only_the_exact_workspace_reuses_the_parent_fence(parent: &u64) {
        let row = Row { id: 1, revision: 4 };
        let later = Row { id: 1, revision: 5 };
        let exact = renewal_is_covered(&RenewalClaim { claims: 1, claimed: Some(&row), parent: Some(parent), renewed: &row }, same_row);
        let changed = renewal_is_covered(&RenewalClaim { claims: 1, claimed: Some(&row), parent: Some(parent), renewed: &later }, same_row);
        let nested = renewal_is_covered(&RenewalClaim { claims: 2, claimed: Some(&row), parent: Some(parent), renewed: &row }, |left: &Row, right: &Row| -> bool requires false, { true });
        let orphan = renewal_is_covered(&RenewalClaim { claims: 1, claimed: Some(&row), parent: None::<&u64>, renewed: &row }, |left: &Row, right: &Row| -> bool requires false, { true });
        let sandbox = renewal_is_covered(&RenewalClaim { claims: 1, claimed: None, parent: Some(parent), renewed: &row }, |left: &Row, right: &Row| -> bool requires false, { true });
        assert(exact && !nested && !orphan && !changed && !sandbox); // checks covered_renewal_rule as work-publication-renewal with work_publication_client::only_the_exact_workspace_reuses_the_parent_fence in work_publication::publication_rules_bind_claims_retries_and_fences
    }

    /// The same renewal has one answer.
    proof fn a_renewal_has_one_answer<'a, T, P, F: Fn(&'a T, &'a T) -> bool>(
        renewal: &RenewalClaim<'a, T, P>, equal: F, one: bool, other: bool,
    )
        requires
            renewed_claim_answers(renewal, equal),
            covered_renewal_rule(renewal, equal, one),
            covered_renewal_rule(renewal, equal, other),
        ensures
            one == other,
    {
    }
}
