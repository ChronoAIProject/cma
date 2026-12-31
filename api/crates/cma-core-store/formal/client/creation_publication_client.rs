use cma_core_store::creation_publication::rules::*;
use cma_kit_mongo::{guarded::{FenceCheck, TransitionOutcome}, transactions::CommitResolution};
use vstd::prelude::*;

verus! {
    pub fn the_last_colon_splits_a_claim(token: &[u8])
        requires
            claim_word(token@), token@.len() == 9,
            (token@[6], token@[7], token@[8]) == (58u8, 58u8, 50u8),
    {
        let split = claim_split(token);
        assert(token@[7] == 58);
        assert(split == Some(7usize)); // checks claim_split_rule with creation_publication_client::the_last_colon_splits_a_claim in creation_publication::a_claim_token_names_its_holder_and_a_positive_fence
    }

    pub fn only_a_positive_number_is_a_fence(holder: &str)
        requires holder@.len() == 3,
    {
        let (none, zero, one) = (token_fence(holder, None), token_fence(holder, Some(0)), token_fence(holder, Some(1)));
        assert(none is None && zero is None && one == Some(1i64)); // checks token_fence_rule with creation_publication_client::only_a_positive_number_is_a_fence in creation_publication::a_claim_token_names_its_holder_and_a_positive_fence
    }

    pub fn a_live_claim_is_judged_by_the_database_clock(holder: &str) {
        let none = live_claim_plan(None);
        let plan = live_claim_plan(Some((holder, 7)));
        let ghost live = plan->0;
        assert(none is None && plan is Some && live.fence == 7 && live.status@ == "running"@ && live.clock@ == "$$NOW"@); // checks live_claim_plan_rule with creation_publication_client::a_live_claim_is_judged_by_the_database_clock in creation_publication::a_live_claim_is_matched_with_all_its_fields
    }

    pub fn a_claim_needs_its_fence_and_one_sealed_row() {
        let unnamed = claim_proceeds(None, ClaimSeen::Token);
        let stale = claim_proceeds(Some(7), ClaimSeen::Fence(FenceCheck::StaleFence));
        let current = claim_proceeds(Some(7), ClaimSeen::Fence(FenceCheck::Current));
        let (lost, sealed) = (claim_proceeds(Some(7), ClaimSeen::Seal(0)), claim_proceeds(Some(7), ClaimSeen::Seal(1)));
        let ghost denied = unnamed == Err::<u64, _>(TransitionOutcome::Superseded) && stale == Err::<u64, _>(TransitionOutcome::StaleFence) && lost == Err::<u64, _>(TransitionOutcome::Superseded);
        assert(denied && current == Ok::<_, TransitionOutcome>(7u64) && sealed == Ok::<_, TransitionOutcome>(7u64)); // checks claim_proceeds_rule with creation_publication_client::a_claim_needs_its_fence_and_one_sealed_row in creation_publication::a_denied_claim_writes_nothing
    }

    pub fn only_an_applied_outcome_is_committed() {
        let applied = commits_outcome(TransitionOutcome::Applied);
        let (superseded, stale) = (commits_outcome(TransitionOutcome::Superseded), commits_outcome(TransitionOutcome::StaleFence));
        assert(applied && !superseded && !stale); // checks commits_outcome_rule with creation_publication_client::only_an_applied_outcome_is_committed in creation_publication::a_claimed_outcome_is_stored_only_by_a_confirmed_commit
    }

    pub fn only_a_confirmed_commit_is_a_success(error: u8) {
        let committed = confirmed_commit::<u8>(CommitResolution::Committed);
        let (retry, unknown, failed) = (confirmed_commit(CommitResolution::Retry(error)), confirmed_commit(CommitResolution::Unknown(error)), confirmed_commit(CommitResolution::Failed(error)));
        let ghost kept = Err::<(), u8>(error);
        assert(committed is Ok && retry == kept && unknown == kept && failed == kept); // checks confirmed_commit_rule with creation_publication_client::only_a_confirmed_commit_is_a_success in creation_publication::a_claimed_outcome_is_stored_only_by_a_confirmed_commit
    }

    pub fn a_sandbox_publishes_only_on_its_own_path(fence: u8, id: &str, other: &str, token: &str)
        requires id@ != other@,
    {
        let nothing = creation_route(None::<u8>, PublishedOrigin::Other, None);
        let direct = creation_route(Some(fence), PublishedOrigin::Manual, None);
        let linked = creation_route(Some(fence), PublishedOrigin::Lifecycle(id), Some((id, token)));
        let foreign = creation_route(Some(fence), PublishedOrigin::Lifecycle(other), Some((id, token)));
        let leased = creation_route(Some(fence), PublishedOrigin::Manual, Some((id, token)));
        let other = creation_route(Some(fence), PublishedOrigin::Other, None);
        let ghost refused = foreign is Refused && leased is Refused && other is Refused;
        assert(nothing is Nothing && direct is Direct && linked is Linked && refused); // checks creation_route_rule with creation_publication_client::a_sandbox_publishes_only_on_its_own_path in creation_publication::a_sandbox_is_published_on_the_path_of_its_origin
    }

    pub fn a_settlement_has_four_attempts() {
        let (first, fourth, fifth) = (settlement_attempt(0), settlement_attempt(3), settlement_attempt(4));
        assert(first && fourth && !fifth); // checks settlement_attempt_rule with creation_publication_client::a_settlement_has_four_attempts in creation_publication::a_lost_settlement_is_repeated_four_times
    }

    pub fn an_unknown_commit_is_never_repeated(error: u8) {
        let settled = creation_settlement_step::<u8, u8>(SettlementEnd::Sent(CommitResolution::Committed));
        let unknown = creation_settlement_step::<u8, u8>(SettlementEnd::Sent(CommitResolution::Unknown(error)));
        let lost = creation_settlement_step::<u8, u8>(SettlementEnd::Failed { transient: Some(true), error });
        let text = creation_settlement_step::<u8, u8>(SettlementEnd::Failed { transient: None, error });
        let ghost kept = unknown == SettlementStep::<u8, u8>::Unacknowledged(error) && text == SettlementStep::<u8, u8>::Refused(error);
        assert(settled is Settled && lost is Again && kept); // checks creation_settlement_step_rule with creation_publication_client::an_unknown_commit_is_never_repeated in creation_publication::every_end_of_a_settlement_has_its_own_step
    }
}
