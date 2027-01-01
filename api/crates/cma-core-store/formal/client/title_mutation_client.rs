use cma_core_store::agent_title_state::mutation::rules::{
    title_attempted_lease, title_empty_metadata, title_user_token,
    claim_identity, settlement, stored_title_authorized, title_projection_matches, ClaimIdentity,
    ClaimMode, Effect, Mutation, Settlement, Source, TitleProjection,
    title_effect_binding, title_effect_bytes, title_effect_envelope, title_effect_legacy_marker,
    TitleEffectCustody, TitleEffectEnvelope, TitleEffectFloor,
    title_claim_millis, title_lease_namespace, title_regeneration_envelope, title_regeneration_read,
    RegenerationLeaseField, TitleLeaseNamespace,
    title_claim_columns, title_request_identity, title_stored_claim_mode, title_stored_source, title_retry_metadata, title_set_at,
    initial_title_metadata, retained_title_fields, title_completion_settled, TitleClaimColumns, TitleClaimRecord,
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

    fn retry_metadata(
        count: Result<Option<i64>, ()>, next: Result<Option<i64>, ()>,
        settled: Result<Option<bool>, ()>, maximum: u32,
    ) {
        let legacy = title_retry_metadata::<i64>(Ok(None), Ok(None), Ok(None), 3);
        assert(legacy matches Ok(metadata) && metadata.attempts == 0 && metadata.next_at.is_none() && !metadata.settled); // checks title_retry_metadata_rule with title_mutation_client::retry_metadata in title_mutation::retry_metadata_preserves_defaults_limits_and_durable_values
        let exact = title_retry_metadata(Ok(Some(3)), Ok(Some(-1i64)), Ok(Some(true)), 3);
        assert(exact matches Ok(metadata) && metadata.attempts == 3 && metadata.next_at == Some(-1i64) && metadata.settled);
        let above = title_retry_metadata::<i64>(Ok(Some(4)), Ok(None), Ok(None), 3);
        assert(above is Err);
        let malformed = title_retry_metadata::<i64>(Ok(None), Ok(None), Err(()), 3);
        assert(malformed is Err);
        let actual = title_retry_metadata(count, next, settled, maximum);
        if let Ok(metadata) = actual {
            assert(count is Ok && next is Ok && settled is Ok);
            assert(metadata.attempts <= maximum);
            assert(metadata.next_at == next->Ok_0);
            assert(metadata.settled == (settled->Ok_0 == Some(true)));
        }
    }

    fn completion_settled(source: Source, terminal_fallback: bool) {
        let retryable = title_completion_settled(Source::Fallback, false);
        assert(!retryable); // checks title_completion_settled_rule with title_mutation_client::completion_settled in title_mutation::only_an_ordinary_fallback_keeps_title_retries_open
        let terminal = title_completion_settled(Source::Fallback, true);
        assert(terminal);
        let generated = title_completion_settled(Source::Generated, false);
        assert(generated);
        let user = title_completion_settled(Source::User, false);
        assert(user);
        let actual = title_completion_settled(source, terminal_fallback);
        assert((!actual) == (source == Source::Fallback && !terminal_fallback));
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

    fn request_identity(holder: &str, token: &str, requested_holder: &str, requested_token: &str) {
        proof! { reveal_strlit("lease-a"); reveal_strlit("lease-b"); reveal_strlit("worker"); reveal_strlit("Worker"); }
        let foreign = title_request_identity("worker", "lease-a", "worker", "lease-b");
        assert(!foreign); // checks title_request_identity_rule with title_mutation_client::request_identity in title_mutation::live_title_claim_reuse_requires_exact_holder_and_token
        let different_holder = title_request_identity("worker", "lease-a", "Worker", "lease-a");
        assert(!different_holder);
        let same = title_request_identity("worker", "lease-a", "worker", "lease-a");
        assert(same);
        let matched = title_request_identity(holder, token, requested_holder, requested_token);
        assert(matched == (holder@ == requested_holder@ && token@ == requested_token@));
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

    fn effect_envelope<T>(floor: TitleEffectFloor, custody: TitleEffectCustody<T>) {
        let lost = title_effect_envelope::<u64>(TitleEffectFloor::Int32(2), TitleEffectCustody::Missing);
        assert(lost is Corrupt); // checks title_effect_envelope_rule with title_mutation_client::effect_envelope in title_mutation::retained_effect_never_falls_back_when_custody_is_missing
        let legacy = title_effect_envelope::<u64>(TitleEffectFloor::Missing, TitleEffectCustody::Missing);
        assert(legacy is Legacy);
        let retained = title_effect_envelope(TitleEffectFloor::Int32(2), TitleEffectCustody::Document(17u64));
        assert(match &retained { TitleEffectEnvelope::Decode(value) => *value == 17, _ => false });
        let actual = title_effect_envelope(floor, custody);
        assert(actual is Legacy ==> floor == TitleEffectFloor::Missing && custody is Missing);
        assert(actual is Decode ==> floor == TitleEffectFloor::Int32(2) && custody is Document);
    }

    fn effect_marker(fields: usize, version: Option<i32>, unresolved: Option<bool>) {
        let extra = title_effect_legacy_marker(3, Some(1), Some(true));
        assert(!extra); // checks title_effect_marker_rule with title_mutation_client::effect_marker in title_mutation::unresolved_marker_requires_exactly_two_fields
        let exact = title_effect_legacy_marker(2, Some(1), Some(true));
        assert(exact);
        let actual = title_effect_legacy_marker(fields, version, unresolved);
        assert(actual == (fields == 2 && version == Some(1i32) && unresolved == Some(true)));
    }

    fn effect_bytes(bytes: usize) {
        let at_limit = title_effect_bytes(4096);
        assert(at_limit); // checks title_effect_bytes_rule with title_mutation_client::effect_bytes in title_mutation::title_custody_size_accepts_the_limit_and_refuses_the_next_byte
        let beyond = title_effect_bytes(4097);
        assert(!beyond);
        let actual = title_effect_bytes(bytes);
        assert(actual == (bytes <= 4096));
    }

    fn effect_binding(version: u32, expected: &str, outer: Option<&str>) {
        proof! { reveal_strlit("agt-one"); reveal_strlit("agt-two"); }
        let foreign = title_effect_binding(1, "agt-one", Some("agt-two"));
        assert(!foreign); // checks title_effect_binding_rule with title_mutation_client::effect_binding in title_mutation::retained_effect_requires_exact_agent_and_record_version
        let exact = title_effect_binding(1, "agt-one", Some("agt-one"));
        assert(exact);
        let wrong_version = title_effect_binding(2, "agt-one", Some("agt-one"));
        assert(!wrong_version);
        let actual = title_effect_binding(version, expected, outer);
        assert(actual ==> version == 1 && outer.is_some() && outer.unwrap()@ == expected@);
    }

    fn regeneration_read(source: Option<Source>) {
        let user = title_regeneration_read(Some(Source::User));
        assert(!user); // checks title_regeneration_read_rule with title_mutation_client::regeneration_read in title_mutation::only_a_fallback_title_can_read_regeneration_custody
        let fallback = title_regeneration_read(Some(Source::Fallback));
        assert(fallback);
        let actual = title_regeneration_read(source);
        assert(actual == (source == Some(Source::Fallback)));
    }

    fn regeneration_envelope<T>(source: Option<Source>, field: RegenerationLeaseField<T>) {
        let rejected = title_regeneration_envelope(Some(Source::Fallback), RegenerationLeaseField::<u64>::Malformed);
        assert(rejected is Err); // checks title_regeneration_envelope_rule with title_mutation_client::regeneration_envelope in title_mutation::fallback_regeneration_decodes_the_original_document_or_refuses_its_type
        let ignored = title_regeneration_envelope(Some(Source::User), RegenerationLeaseField::<u64>::Malformed);
        assert(ignored == Ok(None));
        let retained = title_regeneration_envelope(Some(Source::Fallback), RegenerationLeaseField::Document(42u64));
        assert(retained == Ok(Some(42u64)));
        let selected = title_regeneration_envelope(source, field);
        match selected {
            Ok(Some(value)) => {
                assert(source == Some(Source::Fallback));
                assert(field matches RegenerationLeaseField::Document(original) && original == value);
            }
            Ok(None) => assert(source != Some(Source::Fallback) || field is Empty),
            Err(()) => assert(source == Some(Source::Fallback) && field is Malformed),
        }
    }

    fn lease_namespace(regenerating: bool) {
        let regen = title_lease_namespace(true);
        let ghost scoped = match &regen { TitleLeaseNamespace::Regeneration { parent } => parent@ == "title_regeneration_lease"@, _ => false };
        assert(scoped); // checks title_lease_namespace_rule with title_mutation_client::lease_namespace in title_mutation::regeneration_writes_and_fences_the_exact_nested_lease
        let ordinary = title_lease_namespace(false);
        assert(ordinary is Ordinary);
        let actual = title_lease_namespace(regenerating);
        assert((actual is Regeneration) == regenerating);
    }

    fn milliseconds(elapsed: u128) {
        let boundary = title_claim_millis(i64::MAX as u128);
        assert(boundary == Some(i64::MAX)); // checks title_claim_millis_rule with title_mutation_client::milliseconds in title_mutation::claim_timestamps_keep_the_exact_signed_millisecond_limit
        let excess = title_claim_millis(i64::MAX as u128 + 1);
        assert(excess.is_none());
        let actual = title_claim_millis(elapsed);
        assert(actual.is_some() == (elapsed <= i64::MAX as u128));
        assert(actual.is_some() ==> actual.unwrap() as int == elapsed as int);
    }

    fn claim_columns<T>(completion: bool, columns: TitleClaimColumns<T>) {
        let token = "x".to_owned();
        proof! {
            reveal_strlit("x");
            assert(token@ == "x"@);
            assert(vstd::utf8::encode_utf8("x"@).len() == 1) by (compute);
        }
        let only_token = title_claim_columns(true, TitleClaimColumns::<u64> {
            holder: None, token: Some(token), mode: None, acquired: None, expires: None,
        });
        assert(only_token matches Ok(TitleClaimRecord::UserToken(value)) && value@ == "x"@); // checks title_claim_columns_rule with title_mutation_client::claim_columns in title_mutation::only_completed_claims_may_have_a_user_token_without_other_fields
        let lease = title_claim_columns(false, TitleClaimColumns::<u64> {
            holder: None, token: Some("x".to_owned()), mode: None, acquired: None, expires: None,
        });
        assert(lease.is_err());
        let result = title_claim_columns(completion, columns);
        match result {
            Ok(TitleClaimRecord::UserToken(value)) => {
                assert(completion && columns.token == Some(value));
                assert(columns.holder.is_none() && columns.mode.is_none());
                assert(columns.acquired.is_none() && columns.expires.is_none());
            }
            Ok(TitleClaimRecord::Claim { acquired, expires, .. }) => {
                assert(columns.acquired == Some(acquired) && columns.expires == Some(expires));
            }
            _ => {}
        }
    }

    fn stored_claim_mode(holder: &str, token: &str, mode: &str, acquired: i64, expires: i64) {
        proof! {
            reveal_strlit("w");
            reveal_strlit("x");
            assert(vstd::utf8::encode_utf8("w"@).len() == 1) by (compute);
            assert(vstd::utf8::encode_utf8("x"@).len() == 1) by (compute);
            assert(!"w"@[0].is_whitespace());
        }
        let valid = title_stored_claim_mode("w", "x", "generate", 1_000, 46_000, 45_000);
        assert(valid == Some(ClaimMode::Generate)); // checks title_stored_claim_mode_rule with title_mutation_client::stored_claim_mode in title_mutation::stored_claim_requires_exact_interval_mode_and_bounded_credentials
        let wrong_span = title_stored_claim_mode("w", "x", "generate", 1_000, 45_999, 45_000);
        assert(wrong_span.is_none());
        let actual = title_stored_claim_mode(holder, token, mode, acquired, expires, 45_000);
        assert(actual.is_some() ==> expires as int - acquired as int == 45_000);
        assert(actual == Some(ClaimMode::Generate) ==> mode@ == "generate"@);
        assert(actual == Some(ClaimMode::FallbackOnly) ==> mode@ == "fallback_only"@);
    }

    fn create_fields(title: Option<&str>, created: &str) {
        let named = initial_title_metadata(Some("Initial name"), "1970-01-01T00:00:00Z");
        assert(named.source.is_some() && named.source.unwrap()@ == "user"@); // checks initial_title_metadata_rule with title_mutation_client::create_fields in title_mutation::initial_title_metadata_uses_user_authority_and_original_creation_time
        assert(named.title.is_some() && named.title.unwrap()@ == "Initial name"@);
        assert(named.set_at.is_some() && named.set_at.unwrap()@ == "1970-01-01T00:00:00Z"@);
        let empty = initial_title_metadata(None, "bad date");
        assert(empty.title.is_none() && empty.source.is_none() && empty.set_at.is_none());
        let actual = initial_title_metadata(title, created);
        assert(actual.title == title);
        assert(actual.source.is_some() <==> title.is_some());
        assert(actual.set_at.is_some() <==> title.is_some());
        assert(actual.set_at.is_some() ==> actual.set_at.unwrap()@ == created@);
    }

    fn replacement_fields() {
        let protected = retained_title_fields();
        assert(protected@[16]@ == "title_commit_token"@); // checks retained_title_fields_rule with title_mutation_client::replacement_fields in title_mutation::ordinary_agent_writes_cannot_replace_retained_title_fields
        assert(protected@[1]@ == "title_effect_floor"@ && protected@[2]@ == "title_effect_custody"@);
        assert(protected@[5]@ == "title_settled"@ && protected@[6]@ == "title_regeneration_lease"@);
        assert(protected@[10]@ == "title_lease_holder"@ && protected@[19]@ == "title_commit_expires_at"@);
    }

    fn exact_claim_parts(
        holder: &str, token: &str, mode: ClaimMode, acquired: i64, expires: i64,
    ) {
        use cma_core_store::agent_title_state::mutation::rules::title_claim_identity_parts;
        let exact = title_claim_identity_parts("worker", "token-a", ClaimMode::FallbackOnly, -1, 45_000);
        assert(exact.token@ == "token-a"@); // checks title_claim_identity_parts_rule with title_mutation_client::exact_claim_parts in title_mutation::claim_projection_retains_every_coordinate
        assert(exact.holder@ == "worker"@ && exact.mode == ClaimMode::FallbackOnly);
        assert(exact.acquired_ms == -1 && exact.expires_ms == 45_000);
        let actual = title_claim_identity_parts(holder, token, mode, acquired, expires);
        assert(actual.holder@ == holder@ && actual.token@ == token@ && actual.mode == mode);
        assert(actual.acquired_ms == acquired && actual.expires_ms == expires);
    }

    fn exact_completed_claim(completed: Option<&ClaimIdentity>, requested: &ClaimIdentity) {
        use cma_core_store::agent_title_state::mutation::rules::title_completed_claim_matches;
        let actual = title_completed_claim_matches(completed, requested);
        assert(actual ==> completed.is_some()); // checks title_completed_claim_matches_rule with title_mutation_client::exact_completed_claim in title_mutation::only_the_exact_completed_claim_can_replay
        let absent = title_completed_claim_matches(None, requested);
        assert(!absent);
        let original = title_completed_claim_matches(Some(requested), requested);
        assert(original);
        if actual {
            let stored = completed.unwrap();
            assert(stored.holder@ == requested.holder@ && stored.token@ == requested.token@);
            assert(stored.mode == requested.mode && stored.acquired_ms == requested.acquired_ms
                && stored.expires_ms == requested.expires_ms);
        }
    }

    fn exact_stored_mode(mode: ClaimMode) {
        use cma_core_store::agent_title_state::mutation::rules::title_claim_mode_name;
        proof! { reveal_strlit("generate"); reveal_strlit("fallback_only"); }
        let fallback = title_claim_mode_name(ClaimMode::FallbackOnly);
        assert(fallback@ == "fallback_only"@); // checks title_claim_mode_name_rule with title_mutation_client::exact_stored_mode in title_mutation::claim_modes_keep_the_historical_storage_names
        let generate = title_claim_mode_name(ClaimMode::Generate);
        assert(generate@ == "generate"@);
        let actual = title_claim_mode_name(mode);
        assert((actual@ == "generate"@) == (mode == ClaimMode::Generate));
        assert((actual@ == "fallback_only"@) == (mode == ClaimMode::FallbackOnly));
    }

    fn optional_stored_column(column: cma_core_store::agent_title_state::mutation::rules::TitleOptionalColumn<i64>) {
        use cma_core_store::agent_title_state::mutation::rules::{title_optional_column, TitleOptionalColumn};
        let exact = title_optional_column(TitleOptionalColumn::Value(-7i64));
        assert(exact == Ok(Some(-7i64))); // checks title_optional_column_rule with title_mutation_client::optional_stored_column in title_mutation::optional_title_columns_distinguish_absence_payload_and_corruption
        let absent = title_optional_column::<i64>(TitleOptionalColumn::Absent);
        assert(absent == Ok(None));
        let malformed = title_optional_column::<i64>(TitleOptionalColumn::Malformed);
        assert(malformed is Err);
        let ghost original = column;
        let actual = title_optional_column(column);
        assert((actual is Err) == (original is Malformed));
        assert((actual == Ok(None)) == (original is Absent));
        assert(match original {
            TitleOptionalColumn::Value(value) => actual == Ok(Some(value)),
            _ => true,
        });
    }

    fn claim_field_names(completion: bool) {
        use cma_core_store::agent_title_state::mutation::rules::title_claim_field_names;
        let lease = title_claim_field_names(false);
        let commit = title_claim_field_names(true);
        assert(commit.token@ == "title_commit_token"@); // checks title_claim_field_names_rule with title_mutation_client::claim_field_names in title_mutation::claim_names_preserve_both_disjoint_namespaces
        assert(lease.holder@ == "title_lease_holder"@ && lease.token@ == "title_lease_token"@);
        assert(lease.mode@ == "title_lease_mode"@ && lease.acquired_at@ == "title_lease_acquired_at"@ && lease.expires_at@ == "title_lease_expires_at"@);
        assert(commit.holder@ == "title_commit_holder"@ && commit.mode@ == "title_commit_mode"@ && commit.acquired_at@ == "title_commit_acquired_at"@ && commit.expires_at@ == "title_commit_expires_at"@);
        let actual = title_claim_field_names(completion);
        assert(actual.token@ == if completion { "title_commit_token"@ } else { "title_lease_token"@ });
    }

    fn claim_field_order(fields: cma_core_store::agent_title_state::mutation::rules::ClaimFields) {
        use cma_core_store::agent_title_state::mutation::rules::{title_claim_field_names, title_claim_field_order};
        let commit = title_claim_field_order(title_claim_field_names(true));
        assert(commit@[4]@ == "title_commit_expires_at"@); // checks title_claim_field_order_rule with title_mutation_client::claim_field_order in title_mutation::claim_columns_clear_in_original_order
        assert(commit@[0]@ == "title_commit_holder"@ && commit@[1]@ == "title_commit_token"@);
        let actual = title_claim_field_order(fields);
        assert(actual@[0] == fields.holder && actual@[1] == fields.token && actual@[2] == fields.mode
            && actual@[3] == fields.acquired_at && actual@[4] == fields.expires_at);
    }

    fn exact_completion_metadata(title: &str, source: Source, set_at: &str, token: &str) {
        use cma_core_store::agent_title_state::mutation::rules::title_completion_metadata;
        let user = title_completion_metadata("Title", Source::User, "time", "operation");
        assert(user.token@ == "operation"@); // checks title_completion_metadata_rule with title_mutation_client::exact_completion_metadata in title_mutation::completion_metadata_keeps_the_original_wire_fields
        assert(user.title@ == "Title"@ && user.source@ == "user"@ && user.set_at@ == "time"@);
        assert(user.title_field@ == "title"@ && user.source_field@ == "title_source"@
            && user.set_at_field@ == "title_set_at"@ && user.token_field@ == "title_commit_token"@);
        let actual = title_completion_metadata(title, source, set_at, token);
        assert(actual.title@ == title@ && actual.set_at@ == set_at@ && actual.token@ == token@);
        assert(actual.source@ == match source {
            Source::Fallback => "fallback"@, Source::Generated => "generated"@, Source::User => "user"@,
        });
    }

    fn claim_write_plan(fields: cma_core_store::agent_title_state::mutation::rules::ClaimFields, identity: ClaimIdentity) {
        use cma_core_store::agent_title_state::mutation::rules::{title_claim_field_names, title_claim_identity_parts, title_claim_write_plan, ClaimFieldValue};
        let original = title_claim_identity_parts("worker", "token-a", ClaimMode::FallbackOnly, -5, 44_995);
        let lease = title_claim_write_plan(title_claim_field_names(false), original);
        assert(lease@[4].1 == ClaimFieldValue::Millis(44_995i64)); // checks title_claim_write_plan_rule with title_mutation_client::claim_write_plan in title_mutation::claim_write_keeps_bson_field_order_and_original_values
        assert(lease@[0].0@ == "title_lease_holder"@);
        assert(lease@[0].1 matches ClaimFieldValue::Text(holder) && holder@ == "worker"@);
        assert(lease@[1].0@ == "title_lease_token"@);
        assert(lease@[1].1 matches ClaimFieldValue::Text(token) && token@ == "token-a"@);
        assert(lease@[2].1 matches ClaimFieldValue::Text(mode) && mode@ == "fallback_only"@);
        assert(lease@[3].0@ == "title_lease_acquired_at"@ && lease@[3].1 == ClaimFieldValue::Millis(-5i64));
        let actual = title_claim_write_plan(fields, identity);
        assert(actual@[0] == (fields.holder, ClaimFieldValue::Text(identity.holder)));
        assert(actual@[1] == (fields.token, ClaimFieldValue::Text(identity.token)));
        assert(actual@[3] == (fields.acquired_at, ClaimFieldValue::Millis(identity.acquired_ms)));
        assert(actual@[4] == (fields.expires_at, ClaimFieldValue::Millis(identity.expires_ms)));
    }

    fn optional_title_text(value: Option<&str>) {
        use cma_core_store::agent_title_state::mutation::rules::{title_optional_text, TitleOptionalText};
        let absent = title_optional_text(None);
        assert(absent is Null); // checks title_optional_text_rule with title_mutation_client::optional_title_text in title_mutation::absent_title_is_null_and_present_text_is_exact
        let empty = title_optional_text(Some(""));
        assert(empty matches TitleOptionalText::Text(text) && text@ == ""@);
        let actual = title_optional_text(value);
        assert((actual is Null) == value.is_none());
        assert(match actual {
            TitleOptionalText::Text(text) => text@ == value.unwrap()@,
            TitleOptionalText::Null => value.is_none(),
        });
    }

    fn effect_write_plan(legacy_unresolved: bool) {
        use cma_core_store::agent_title_state::mutation::rules::title_effect_write_plan;
        let initial = title_effect_write_plan(false);
        assert(initial.floor == 1); // checks title_effect_write_plan_rule with title_mutation_client::effect_write_plan in title_mutation::title_effect_wire_keeps_floor_and_exact_nullable_marker
        assert(initial.marker.is_none());
        let retained = title_effect_write_plan(true);
        assert(retained.floor == 2 && retained.marker.is_some());
        assert(retained.floor_field@ == "title_effect_floor"@ && retained.custody_field@ == "title_effect_custody"@);
        assert(retained.marker.unwrap().version == 1 && retained.marker.unwrap().unresolved);
        let actual = title_effect_write_plan(legacy_unresolved);
        assert(actual.marker.is_some() == legacy_unresolved);
        assert((actual.floor == 2) == legacy_unresolved);
    }

    fn exact_mutation_view(
        mutation: &cma_core_store::agent_title_state::mutation::rules::TitleMutationData<u64, u64, u64, u64>,
    ) {
        use cma_core_store::agent_title_state::mutation::rules::{
            title_mutation_view, TitleMutationData, TitleMutationView,
        };
        let user = TitleMutationData::<u64, u64, u64, u64>::User {
            id: 7, title: 9, set_at: "time".to_owned(), operation_token: "token".to_owned(),
        };
        let exact = title_mutation_view(&user);
        assert(exact matches TitleMutationView::User { operation_token, .. } && operation_token@ == "token"@); // checks title_mutation_view_rule with title_mutation_client::exact_mutation_view in title_mutation::mutation_accessors_keep_exact_user_and_automatic_values
        assert(exact matches TitleMutationView::User { id, title, set_at, .. }
            && *id == 7 && *title == 9 && set_at@ == "time"@);
        let automatic = TitleMutationData::<u64, u64, u64, u64>::Automatic {
            claim: 11, title: 13, source: 17, set_at: "auto".to_owned(),
        };
        let exact = title_mutation_view(&automatic);
        assert(exact matches TitleMutationView::Automatic { claim, title, source, set_at }
            && *claim == 11 && *title == 13 && *source == 17 && set_at@ == "auto"@);
        let actual = title_mutation_view(mutation);
        assert(match mutation {
            TitleMutationData::Automatic { claim, title, source, set_at } => match actual {
                TitleMutationView::Automatic { claim: c, title: t, source: s, set_at: at } =>
                    *c == *claim && *t == *title && *s == *source && at@ == set_at@,
                _ => false,
            },
            TitleMutationData::User { id, title, set_at, operation_token } => match actual {
                TitleMutationView::User { id: i, title: t, set_at: at, operation_token: token } =>
                    *i == *id && *t == *title && at@ == set_at@ && token@ == operation_token@,
                _ => false,
            },
        });
    }

    fn mutation_source(
        mutation: &cma_core_store::agent_title_state::mutation::rules::TitleMutationData<u64, u64, u64, Source>,
    ) {
        use cma_core_store::agent_title_state::mutation::rules::{title_mutation_source, TitleMutationData};
        let user = Source::User;
        let set = TitleMutationData::<u64, u64, u64, Source>::User {
            id: 7, title: 9, set_at: "time".to_owned(), operation_token: "token".to_owned(),
        };
        let selected = title_mutation_source(&set, &user);
        assert(*selected == Source::User); // checks title_mutation_source_rule with title_mutation_client::mutation_source in title_mutation::mutation_accessors_keep_exact_user_and_automatic_values
        let automatic = TitleMutationData::<u64, u64, u64, Source>::Automatic {
            claim: 11, title: 13, source: Source::Fallback, set_at: "auto".to_owned(),
        };
        let selected = title_mutation_source(&automatic, &user);
        assert(*selected == Source::Fallback);
        let actual = title_mutation_source(mutation, &user);
        assert(mutation matches TitleMutationData::Automatic { source, .. } ==> *actual == *source);
        assert(mutation is User ==> *actual == Source::User);
    }

    fn mutation_success(
        mutation: &cma_core_store::agent_title_state::mutation::rules::TitleMutationData<u64, u64, u64, u64>,
    ) {
        use cma_core_store::agent_title_state::mutation::rules::{title_mutation_success, TitleMutationData, TitleOutcomeData};
        let set = TitleMutationData::<u64, u64, u64, u64>::User {
            id: 7, title: 9, set_at: "time".to_owned(), operation_token: "token".to_owned(),
        };
        let published = title_mutation_success(&set, 5u64);
        assert(published == TitleOutcomeData::User(5u64)); // checks title_mutation_success_rule with title_mutation_client::mutation_success in title_mutation::mutation_accessors_keep_exact_user_and_automatic_values
        let actual = title_mutation_success(mutation, 5u64);
        assert(mutation is User ==> actual == TitleOutcomeData::User(5u64));
        assert(mutation is Automatic ==> actual == TitleOutcomeData::<u64>::Automatic(true));
    }

    fn settlement_outcome(completed: bool) {
        use cma_core_store::agent_title_state::mutation::rules::{title_settlement_outcome, Settlement, TitleOutcomeData};
        let already = title_settlement_outcome(Settlement::AlreadySet, 5u64);
        assert(already == Some(TitleOutcomeData::User(5u64))); // checks title_settlement_outcome_rule with title_mutation_client::settlement_outcome in title_mutation::a_settled_change_reports_its_own_answer
        let open = title_settlement_outcome(Settlement::Proceed, 5u64);
        assert(open is None);
        let automatic = title_settlement_outcome(Settlement::Automatic(completed), 5u64);
        assert(automatic == Some(TitleOutcomeData::<u64>::Automatic(completed)));
    }

    fn attempt_flag(attempted: bool) {
        use cma_core_store::agent_title_state::mutation::rules::{title_attempt_recorded, TitleOptionalColumn};
        let absent = title_attempt_recorded(TitleOptionalColumn::Absent);
        let stored = title_attempt_recorded(TitleOptionalColumn::Value(attempted));
        let malformed = title_attempt_recorded(TitleOptionalColumn::Malformed);
        assert(absent == Ok::<bool, ()>(false) && stored == Ok::<bool, ()>(attempted) && malformed is Err); // checks title_attempt_recorded_rule with title_mutation_client::attempt_flag in title_mutation::each_stored_type_is_read_by_its_column
    }

    fn other_projection(retained: Option<&str>) {
        let refused = title_projection_matches(retained, TitleProjection::Other);
        assert(!refused);
    }
}
