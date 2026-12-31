use cma_core_store::agent_title_state::mutation::rules::{
    claim_identity, settlement, stored_title_authorized, title_attempted_lease, title_empty_metadata,
    title_projection_matches, title_set_at, title_stored_source, title_user_token, ClaimIdentity,
    ClaimMode, Effect, Mutation, Settlement, Source, TitleProjection,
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

    fn title_set_at_selection(recorded: Option<&str>, creation: &str) {
        proof! { reveal_strlit("recorded"); reveal_strlit("creation"); }
        let chosen = title_set_at(Some("recorded"), "creation");
        assert(chosen@ == "recorded"@); // checks title_set_at_rule with title_mutation_client::title_set_at_selection in title_mutation::title_timestamp_validates_the_selected_recorded_or_creation_value
        let from_creation = title_set_at(None, "creation");
        assert(from_creation@ == "creation"@);
        let observed = title_set_at(recorded, creation);
        assert(recorded.is_some() ==> observed@ == recorded.unwrap()@);
        assert(recorded.is_none() ==> observed@ == creation@);
    }

    fn stored_title_source(stored: Option<&str>) {
        proof! { reveal_strlit(""); reveal_strlit("user"); reveal_strlit("generated"); reveal_strlit("fallback"); }
        let absent = title_stored_source(None);
        assert(absent == Ok(Source::User));
        let empty = title_stored_source(Some(""));
        assert(empty is Err); // checks title_stored_source_rule with title_mutation_client::stored_title_source in title_mutation::stored_source_defaults_only_for_missing_metadata
        let fallback = title_stored_source(Some("fallback"));
        assert(fallback == Ok(Source::Fallback));
        let selected = title_stored_source(stored);
        assert(selected == Ok(Source::User) ==> stored.is_none() || stored.unwrap()@ == "user"@);
        assert(selected == Ok(Source::Generated) ==> stored.is_some() && stored.unwrap()@ == "generated"@);
        assert(selected == Ok(Source::Fallback) ==> stored.is_some() && stored.unwrap()@ == "fallback"@);
    }

    fn projection(retained: Option<&str>, projected: TitleProjection) {
        proof! { reveal_strlit("Original"); reveal_strlit("Different"); }
        let hidden = title_projection_matches(Some("Original"), TitleProjection::Null);
        assert(!hidden); // checks title_projection_rule with title_mutation_client::projection in title_mutation::legacy_missing_projection_and_explicit_null_have_distinct_meaning
        let legacy = title_projection_matches(Some("Original"), TitleProjection::Missing);
        assert(legacy);
        let conflict = title_projection_matches(Some("Original"), TitleProjection::Text("Different"));
        assert(!conflict);
        let exact = title_projection_matches(Some("Original"), TitleProjection::Text("Original"));
        assert(exact);
        let actual = title_projection_matches(retained, projected);
        assert(projected is Missing ==> actual);
        assert(projected is Null ==> actual == retained.is_none());
    }

    fn stored_authority(source: Source, attempted: bool, has_lease: bool, completed: Option<ClaimMode>) {
        let wrong_mode = stored_title_authorized(Source::Generated, true, false, Some(ClaimMode::FallbackOnly));
        assert(!wrong_mode); // checks stored_title_authority_rule with title_mutation_client::stored_authority in title_mutation::only_exact_completed_authority_supports_a_stored_title
        let fallback = stored_title_authorized(Source::Fallback, true, false, Some(ClaimMode::FallbackOnly));
        assert(fallback);
        let generated = stored_title_authorized(Source::Generated, true, false, Some(ClaimMode::Generate));
        assert(generated);
        let user = stored_title_authorized(Source::User, false, false, None);
        assert(user);
        let active = stored_title_authorized(Source::User, false, true, None);
        assert(!active);
        let actual = stored_title_authorized(source, attempted, has_lease, completed);
        assert(actual ==> !has_lease);
        assert(actual && source == Source::Generated ==> attempted && completed == Some(ClaimMode::Generate));
        assert(actual && source == Source::User ==> completed.is_none());
    }

    fn empty_metadata(source: bool, set_at: bool, completed: bool, token: bool) {
        let unsolicited = title_empty_metadata(false, false, false, true);
        assert(!unsolicited); // checks title_empty_metadata_rule with title_mutation_client::empty_metadata in title_mutation::absent_title_refuses_any_settlement_metadata
        let legacy = title_empty_metadata(false, false, false, false);
        assert(legacy);
        let actual = title_empty_metadata(source, set_at, completed, token);
        assert(actual == (!source && !set_at && !completed && !token));
    }

    fn user_token<T>(source: Option<Source>, token: Option<T>) {
        let foreign = title_user_token(Some(Source::Generated), Some(7u64));
        assert(foreign == Err(())); // checks title_user_token_rule with title_mutation_client::user_token in title_mutation::only_a_stored_user_title_preserves_its_token
        let retained = title_user_token(Some(Source::User), Some(7u64));
        assert(retained == Ok(Some(7u64)));
        let missing = title_user_token::<u64>(None, None);
        assert(missing == Ok(None));
        let actual = title_user_token(source, token);
        assert(source == Some(Source::User) ==> actual == Ok(token));
        assert(source.is_some() && source != Some(Source::User) && token.is_some() ==> actual == Err(()));
    }

    fn attempted_lease(lease: bool, attempted: bool) {
        let unattempted = title_attempted_lease(true, false);
        assert(!unattempted); // checks title_attempted_lease_rule with title_mutation_client::attempted_lease in title_mutation::every_retained_lease_requires_a_recorded_attempt
        let resumed = title_attempted_lease(true, true);
        assert(resumed);
        let absent = title_attempted_lease(false, false);
        assert(absent);
        let actual = title_attempted_lease(lease, attempted);
        assert(actual == (!lease || attempted));
    }
}
