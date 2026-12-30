use cma_core_store::agent_title_state::mutation::rules::{
    claim_identity, settlement, ClaimIdentity, ClaimMode, Effect, Mutation, Settlement, Source,
};
use vstd::prelude::*;

verus! {
    fn exact_claim(stored: &ClaimIdentity, requested: &ClaimIdentity) {
        proof! { reveal_strlit("token-a"); reveal_strlit("token-b"); }
        let claim = ClaimIdentity {
            holder: "worker", token: "token-a", mode: ClaimMode::Generate,
            acquired_ms: 1_000, expires_ms: 46_000,
        };
        let same = claim_identity(&claim, &claim);
        assert(same);
        let foreign = ClaimIdentity { token: "token-b", ..claim };
        let refused = claim_identity(&claim, &foreign);
        assert(!refused); // checks title_claim_identity_rule with title_mutation_client::exact_claim in title_mutation::claim_matches_every_retained_field
        let observed = claim_identity(stored, requested);
        assert(observed ==> stored.holder@ == requested.holder@
            && stored.token@ == requested.token@
            && stored.mode == requested.mode
            && stored.acquired_ms == requested.acquired_ms
            && stored.expires_ms == requested.expires_ms);
    }

    fn accepted_title(requested: ClaimIdentity, kept: &str, proposed: &str) {
        proof! { reveal_strlit("retained title"); reveal_strlit("different title"); }
        let claim = ClaimIdentity {
            holder: "worker", token: "token-a", mode: ClaimMode::Generate,
            acquired_ms: 1_000, expires_ms: 46_000,
        };
        let wrong = settlement(None, Mutation::Automatic {
            effect: Effect::Accepted("retained title"), proposed: "different title",
            source: Source::Generated, requested: claim, completion: None, lease: Some(claim),
        });
        assert(wrong == Settlement::Automatic(false)); // checks title_settlement_rule with title_mutation_client::accepted_title in title_mutation::title_settlement_requires_the_retained_result_and_claim
        let exact = settlement(Some(Source::Fallback), Mutation::Automatic {
            effect: Effect::Accepted("retained title"), proposed: "retained title",
            source: Source::Generated, requested: claim, completion: None, lease: Some(claim),
        });
        assert(exact == Settlement::Proceed);

        let observed = settlement(None, Mutation::Automatic {
            effect: Effect::Accepted(kept), proposed, source: Source::Generated,
            requested, completion: None, lease: Some(requested),
        });
        assert(observed == Settlement::Proceed ==> kept@ == proposed@
            && requested.mode == ClaimMode::Generate);
    }
}
