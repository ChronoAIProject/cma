use cma_effective_config::checked_observation as observation;
use cma_effective_config::{Mode, Scope};
use observation::{Code, RowSelection};

verus! {

pub fn check_scope(scope: Scope, mode: Mode) {
    let applies = observation::scope_applies(scope, mode);
    let ghost expected = match scope {
        Scope::Serve => mode != Mode::OperatorCommand && mode != Mode::Build,
        Scope::Execution => mode == Mode::Execution,
        Scope::BackendFree => mode == Mode::BackendFree,
        Scope::OperatorCommand => mode == Mode::OperatorCommand,
        Scope::Build => mode == Mode::Build,
    };
    assert(applies == expected); // checks scope_rule as observation_scope with check_scope in observation::scope_matrix_keeps_every_mode_and_discards_out_of_scope_values
}

proof fn scope_examples() {
    assert(observation::scope_rule(Scope::Serve, Mode::BackendFree, true));
    assert(observation::scope_rule(Scope::Serve, Mode::Execution, true));
    assert(observation::scope_rule(Scope::Serve, Mode::OperatorCommand, false));
    assert(observation::scope_rule(Scope::Serve, Mode::Build, false));
    assert(observation::scope_rule(Scope::Execution, Mode::BackendFree, false));
    assert(observation::scope_rule(Scope::BackendFree, Mode::Execution, false));
    assert(observation::scope_rule(Scope::OperatorCommand, Mode::OperatorCommand, true));
    assert(observation::scope_rule(Scope::Build, Mode::Build, true));
}

pub fn check_entry(owned: bool, valid: bool) {
    let refusal = observation::entry_refusal(owned, valid);
    let ghost expected = match (owned, valid) {
        (true, true) => None,
        (true, false) => Some(Code::InvalidDescriptor),
        (false, _) => Some(Code::Unregistered),
    };
    assert(refusal == expected); // checks entry_rule as observation_entry with check_entry in observation::descriptor_identity_refuses_same_name_but_still_performs_the_read
}

proof fn entry_examples() {
    assert(observation::entry_rule(false, false, Some(Code::Unregistered)));
    assert(observation::entry_rule(false, true, Some(Code::Unregistered)));
    assert(observation::entry_rule(true, false, Some(Code::InvalidDescriptor)));
    assert(observation::entry_rule(true, true, None));
}

pub fn check_conflict() {
    use observation::{Observed, PublicValue};
    use cma_effective_config::{Origin, State};

    let stored = Observed { state: State::Effective, origin: Some(Origin::Default), value: Some(PublicValue::Boolean(false)) };
    let offered = Observed { state: State::Effective, origin: Some(Origin::Env), value: Some(PublicValue::Boolean(false)) };
    let same = observation::reject_conflict(false, Some(&stored), &stored);
    let changed_origin = observation::reject_conflict(false, Some(&stored), &offered);
    let fresh = observation::reject_conflict(true, Some(&stored), &offered);
    let first = observation::reject_conflict(false, None, &offered);
    assert(!same && changed_origin && !fresh && !first); // checks conflict_rule as observation_conflict with check_conflict in observation::repeated_claims_need_a_fresh_read_to_replace_value_or_origin
}

pub fn check_no_conflict_on_first_or_pending(stored: Option<&observation::Observed>, offered: &observation::Observed) {
    let first = observation::reject_conflict(false, None, offered);
    let fresh = observation::reject_conflict(true, stored, offered);
    assert(!first && !fresh);
}

pub fn check_observation_update() {
    use observation::{Observed, ObservationUpdate, PublicValue};
    use cma_effective_config::{Origin, State};

    let stored = Observed { state: State::Effective, origin: Some(Origin::Env), value: Some(PublicValue::Boolean(false)) };
    let ghost exact = Observed { state: State::Effective, origin: Some(Origin::Env), value: Some(PublicValue::Boolean(true)) };
    let refused = observation::plan_observation_update(false, Some(&stored),
        Observed { state: State::Effective, origin: Some(Origin::Env), value: Some(PublicValue::Boolean(true)) });
    let replaced = observation::plan_observation_update(true, Some(&stored),
        Observed { state: State::Effective, origin: Some(Origin::Env), value: Some(PublicValue::Boolean(true)) });
    let first = observation::plan_observation_update(false, None,
        Observed { state: State::Effective, origin: Some(Origin::Env), value: Some(PublicValue::Boolean(true)) });
    let ghost correct_update = refused == ObservationUpdate::Report(Code::ConflictingObservation)
        && replaced == ObservationUpdate::Store { pending: false, observation: exact }
        && first == ObservationUpdate::Store { pending: false, observation: exact };
    assert(correct_update); // checks observation_update_rule as observation_update with check_observation_update in observation::repeated_claims_need_a_fresh_read_to_replace_value_or_origin
}

pub fn check_published_value() {
    use observation::PublishedValue;
    let protected = observation::publish_value(true, true, Some(37u8));
    let missing = observation::publish_value::<u8>(false, true, None);
    let absent = observation::publish_value::<u8>(false, false, None);
    let public = observation::publish_value(false, true, Some(41u8));
    let ghost exact = protected.0 && protected.1 is Redacted && missing.0 && missing.1 is Redacted
        && !absent.0 && absent.1 is Null && public == (false, PublishedValue::Original(41u8));
    assert(exact); // checks published_value_rule as published_value with check_published_value in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

pub fn check_projection(protected: bool, produced_value: bool) {
    let report = observation::missing_public_projection(protected, produced_value);
    assert((protected || produced_value) == !report); // checks projection_rule as observation_projection with check_projection in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

proof fn projection_examples() {
    assert(observation::projection_rule(false, false, true));
    assert(observation::projection_rule(true, false, false));
    assert(observation::projection_rule(false, true, false));
    assert(observation::projection_rule(true, true, false));
}

pub fn check_bundle(protected: bool) {
    let value = observation::bundle_value(protected);
    let ghost correct = match value {
        None => protected,
        Some(text) => !protected && text@ == "[EXPANDED]"@,
    };
    assert(correct); // checks bundle_rule as observation_bundle with check_bundle in observation::canonical_domains_keep_literal_inputs_and_distinct_hashes
}

proof fn bundle_examples() {
    assert(observation::bundle_rule(true, None));
    assert(observation::bundle_rule(false, Some("[EXPANDED]")));
    assert(!observation::bundle_rule(false, None));
}

pub fn check_mark(effective: bool, deferred_matches: Option<bool>) {
    let allowed = observation::mark_allowed(effective, deferred_matches);
    let ghost refused = effective || deferred_matches == Some(false);
    assert(!allowed == refused); // checks mark_rule as observation_mark with check_mark in observation::marking_has_exact_deferred_reason_and_never_asserts_effectiveness
}

proof fn mark_examples() {
    assert(observation::mark_rule(false, Some(false), false));
    assert(observation::mark_rule(false, Some(true), true));
    assert(observation::mark_rule(false, None, true));
    assert(observation::mark_rule(true, None, false));
}

pub fn check_row(applies: bool, entry: Option<(bool, Option<u8>)>, fallback: Option<u16>) {
    let result = observation::select_row(applies, entry, fallback);
    let ghost no_evidence = entry == None || entry == Some((false, None));
    let ghost pending = match entry {
        Some((pending, _)) => pending,
        None => false,
    };
    let ghost correct = match result {
        RowSelection::OutsideScope => !applies,
        RowSelection::UnresolvedRead => applies && pending,
        RowSelection::Observed(value) => applies && entry == Some((false, Some(value))),
        RowSelection::Deferred(reason) => applies && no_evidence && fallback == Some(reason),
        RowSelection::MissingObservation => applies && no_evidence && fallback is None,
    };
    assert(correct); // checks row_rule as observation_row with check_row in observation::row_selection_prioritizes_scope_then_pending_then_saved_then_deferred
}

proof fn row_examples() {
    let saved = Some((false, Some(11u8)));
    let pending = Some((true, Some(11u8)));
    assert(observation::row_rule(false, pending, Some(29u16), RowSelection::OutsideScope));
    assert(observation::row_rule(true, pending, Some(29u16), RowSelection::UnresolvedRead));
    assert(observation::row_rule(true, saved, Some(29u16), RowSelection::Observed(11u8)));
    assert(observation::row_rule(true, Some((false, None::<u8>)), Some(29u16), RowSelection::Deferred(29u16)));
    assert(observation::row_rule::<u8, u16>(true, None, None, RowSelection::MissingObservation));
}

pub fn check_redaction(protected: bool, effective: bool, has_value: bool) {
    let redacted = observation::row_redacted(protected, effective, has_value);
    let ghost expected = if effective && !has_value { true } else { protected };
    assert(redacted == expected); // checks redaction_rule as observation_redaction with check_redaction in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

proof fn redaction_examples() {
    assert(observation::redaction_rule(true, false, true, true));
    assert(observation::redaction_rule(false, false, false, false));
    assert(observation::redaction_rule(false, true, false, true));
    assert(observation::redaction_rule(false, true, true, false));
}

pub fn check_effective(effective: bool, redacted: bool, container: bool) {
    let include = observation::in_effective_hash(effective, redacted, container);
    assert(!include == (!effective || redacted || container)); // checks effective_rule as observation_effective with check_effective in observation::canonical_domains_keep_literal_inputs_and_distinct_hashes
}

proof fn effective_examples() {
    assert(observation::effective_rule(true, false, false, true));
    assert(observation::effective_rule(true, true, false, false));
    assert(observation::effective_rule(false, false, false, false));
    assert(observation::effective_rule(true, false, true, false));
}

pub fn check_visibility(protected: bool) {
    let label = observation::registry_visibility(protected);
    assert((protected && label@ == "protected"@) || (!protected && label@ == "public"@)); // checks visibility_rule as observation_visibility with check_visibility in observation::canonical_domains_keep_literal_inputs_and_distinct_hashes
}

proof fn visibility_examples() {
    assert(observation::visibility_rule(true, "protected"));
    assert(observation::visibility_rule(false, "public"));
}

pub fn check_unresolved(protected: bool, deferred: bool, redacted: bool) {
    let include = observation::unresolved_public(protected, deferred, redacted);
    assert(!include == (protected || (!deferred && !redacted))); // checks unresolved_rule as observation_unresolved with check_unresolved in observation::canonical_domains_keep_literal_inputs_and_distinct_hashes
}

proof fn unresolved_examples() {
    assert(observation::unresolved_rule(true, true, true, false));
    assert(observation::unresolved_rule(false, true, false, true));
    assert(observation::unresolved_rule(false, false, true, true));
    assert(observation::unresolved_rule(false, false, false, false));
}

pub fn check_completion(unresolved: usize, errors: usize) {
    let complete = observation::hash_complete(unresolved, errors);
    assert(!complete == (unresolved > 0 || errors > 0)); // checks completion_rule as observation_completion with check_completion in observation::completeness_requires_neither_deferred_rows_nor_errors
}

proof fn completion_examples() {
    assert(observation::completion_rule(0, 0, true));
    assert(observation::completion_rule(1, 0, false));
    assert(observation::completion_rule(0, 1, false));
    assert(observation::completion_rule(1, 1, false));
}

}

verus! {

pub fn check_projection_gate(protected: bool, projected: Option<u8>) {
    let projector = || -> (result: Option<u8>)
        requires !protected,
        ensures result == projected
    {
        projected
    };
    let value = observation::project_if_public(protected, projector);
    let ghost expected = if !protected { projected } else { None };
    assert(value == expected); // checks projection_result as observation_projection_gate with check_projection_gate in projection::origin_lists_keep_order_and_refuse_the_whole_invalid_list
}

}

verus! {

pub fn check_protection(explicit: bool, file: bool, sensitive: bool) {
    let result = observation::protect_descriptor(explicit, file, sensitive);
    assert(result == (explicit || file || sensitive)); // checks protection_rule as observation_protection with check_protection in observation::descriptor_protection_keeps_the_original_name_rules
}

proof fn passwd_is_sensitive(name: Seq<u8>)
    requires name =~= seq![112u8, 97, 115, 115, 119, 100],
    ensures observation::folded_contains_rule(name, observation::sensitive_words()[5], true),
{
    assert(observation::sensitive_words()[5] =~= name);
    assert forall |index: int| 0 <= index < name.len() implies
        observation::fold_ascii(#[trigger] name[index]) == name[index] by {
        assert(index == 0 || index == 1 || index == 2 || index == 3 || index == 4 || index == 5);
    }
    assert(observation::match_at(name, name, 0));
}

pub fn check_passwd_is_protected() {
    let name: &[u8] = &[b'p', b'a', b's', b's', b'w', b'd'];
    let protected = observation::descriptor_protected(observation::Kind::Integer, name);
    proof { passwd_is_sensitive(name@); }
    assert(protected);
}

pub fn check_descriptor_protection() {
    let protected = observation::descriptor_protected(observation::Kind::Protected, &[]);
    assert(protected); // checks descriptor_protection_rule as descriptor_protection with check_descriptor_protection in observation::descriptor_protection_keeps_the_original_name_rules
}

proof fn protection_examples() {
    assert(observation::protection_rule(true, false, false, true));
    assert(observation::protection_rule(false, true, false, true));
    assert(observation::protection_rule(false, false, true, true));
    assert(observation::protection_rule(false, false, false, false));
}

}

use cma_effective_config::{BundleId, Origin, Reason, State};

verus! {

spec fn same_wire_text(actual: Option<&str>, expected: Option<&str>) -> bool {
    match expected {
        None => actual is None,
        Some(text) => actual is Some && (actual->Some_0)@ == text@,
    }
}

pub fn check_origin_fields(origin: Option<Origin>) {
    let fields = observation::origin_fields(origin);
    let ghost (source, via, bundle) = match origin {
        None => (None, None, None),
        Some(Origin::Default) => (Some("default"), None, None),
        Some(Origin::Env) => (Some("env"), None, None),
        Some(Origin::SecretFile) => (Some("env"), Some("secret_file"), None),
        Some(Origin::Derived) => (Some("default"), Some("derived"), None),
        Some(Origin::FeatureBundle(BundleId::FeatureSwitches)) =>
            (Some("feature_bundle"), Some("feature_switches"), Some("CHRONO_FEATURE_SWITCHES")),
        Some(Origin::FeatureBundle(BundleId::RepositoryRuntimeImages)) =>
            (Some("feature_bundle"), Some("repository_runtime_images"), Some("CHRONO_REPOSITORY_RUNTIME_IMAGES")),
        Some(Origin::StandaloneOverride(BundleId::FeatureSwitches)) =>
            (Some("standalone_override"), Some("feature_switches"), Some("CHRONO_FEATURE_SWITCHES")),
        Some(Origin::StandaloneOverride(BundleId::RepositoryRuntimeImages)) =>
            (Some("standalone_override"), Some("repository_runtime_images"), Some("CHRONO_REPOSITORY_RUNTIME_IMAGES")),
    };
    let ghost correct = same_wire_text(fields.source, source)
        && same_wire_text(fields.via, via)
        && same_wire_text(fields.bundle, bundle);
    assert(correct); // checks origin_fields_rule as observation_origin_fields with check_origin_fields in observation::all_origins_keep_their_exact_source_via_and_bundle_fields
}

proof fn origin_field_examples() {
    assert(observation::origin_fields_rule(None, observation::OriginFields {
        source: None, via: None, bundle: None,
    }));
    assert(observation::origin_fields_rule(Some(Origin::SecretFile), observation::OriginFields {
        source: Some("env"), via: Some("secret_file"), bundle: None,
    }));
    assert(observation::origin_fields_rule(
        Some(Origin::StandaloneOverride(BundleId::FeatureSwitches)),
        observation::OriginFields {
            source: Some("standalone_override"), via: Some("feature_switches"),
            bundle: Some("CHRONO_FEATURE_SWITCHES"),
        },
    ));
}

pub fn check_state_fields(state: State) {
    let fields = observation::state_fields(state);
    let ghost (label, reason) = match state {
        State::Effective => ("effective", None),
        State::NotApplicable(reason) => ("not_applicable", Some(reason)),
        State::IgnoredCompat(reason) => ("ignored_compat", Some(reason)),
        State::Deferred(reason) => ("deferred", Some(reason)),
    };
    assert(fields.0@ == label@ && fields.1 == reason); // checks state_fields_rule as observation_state_fields with check_state_fields in observation::marking_has_exact_deferred_reason_and_never_asserts_effectiveness
}

proof fn state_field_examples() {
    assert(observation::state_fields_rule(State::Effective, ("effective", None)));
    assert(observation::state_fields_rule(
        State::NotApplicable(Reason::ConditionDisabled),
        ("not_applicable", Some(Reason::ConditionDisabled)),
    ));
    assert(observation::state_fields_rule(
        State::IgnoredCompat(Reason::CompatibilityInput),
        ("ignored_compat", Some(Reason::CompatibilityInput)),
    ));
    assert(observation::state_fields_rule(
        State::Deferred(Reason::RequestRead),
        ("deferred", Some(Reason::RequestRead)),
    ));
}

pub fn check_folded_match() {
    let name: &[u8] = &[b'a', b'F', b'i', b'L', b'e'];
    let file: &[u8] = &[b'f', b'i', b'l', b'e'];
    let matched = observation::folded_match_at(name, file, 1);
    let misplaced = observation::folded_match_at(name, file, 0);
    assert(matched && !misplaced); // checks folded_match_rule as protection_match with check_folded_match in observation::descriptor_protection_keeps_the_original_name_rules
}

pub fn check_folded_suffix() {
    let suffix = observation::folded_suffix(&[b'x', b'_', b'F'], &[b'_', b'f']);
    let prefix = observation::folded_suffix(&[b'_', b'f', b'x'], &[b'_', b'f']);
    assert(suffix && !prefix); // checks folded_suffix_rule as protection_suffix with check_folded_suffix in observation::descriptor_protection_keeps_the_original_name_rules
}

pub fn check_folded_contains() {
    let name: &[u8] = &[b'x', b'K', b'E', b'Y', b'x'];
    let pattern: &[u8] = &[b'k', b'e', b'y'];
    let found = observation::folded_contains(name, pattern);
    let overlong = observation::folded_contains(pattern, name);
    proof {
        assert(observation::match_at(name@, pattern@, 1));
    }
    assert(found && !overlong); // checks folded_contains_rule as protection_contains with check_folded_contains in observation::descriptor_protection_keeps_the_original_name_rules
}

pub fn check_registered_identity_reaches_last_entry() {
    let first = 3u64;
    let last = 17u64;
    let absent = 42u64;
    let registry: &[&u64] = &[&first, &last];
    let compare = |pair: (&u64, &u64)| -> (same: bool)
        ensures same == (*pair.0 == *pair.1)
    { *pair.0 == *pair.1 };
    proof {
        assert(registry@ =~= seq![&first, &last]);
        assert(compare.ensures(((&last, &last),), true));
        assert(exists |i: int| 0 <= i < registry@.len()
            && #[trigger] compare.ensures(((registry@[i], &last),), true));
        assert forall |i: int| 0 <= i < registry@.len() implies
            !#[trigger] compare.ensures(((registry@[i], &absent),), true) by {
            assert(i == 0 || i == 1);
            assert(*registry@[i] == 3u64 || *registry@[i] == 17u64);
        }
    }
    let reached = observation::contains_descriptor(registry, &last, compare);
    let missing = observation::contains_descriptor(registry, &absent, compare);
    assert(reached && !missing); // checks registered_identity as descriptor_identity_witness with check_registered_identity_reaches_last_entry in observation::ownership_reaches_the_last_handle_and_refuses_an_identical_impostor
}

pub fn check_descriptor_entry_prioritizes_absent_identity(
    clean: &cma_effective_config::Descriptor,
    malformed: &cma_effective_config::Descriptor,
)
    requires
        cma_effective_config::checked_descriptor_validity::descriptor_rule(
            cma_effective_config::checked_descriptor_validity::descriptor_input(clean).0,
            cma_effective_config::checked_descriptor_validity::descriptor_input(clean).1,
            cma_effective_config::checked_descriptor_validity::descriptor_input(clean).2,
            cma_effective_config::checked_descriptor_validity::descriptor_input(clean).3 is Deferred,
            cma_effective_config::checked_descriptor_validity::descriptor_input(clean).4 is Some,
            true,
        ),
        cma_effective_config::checked_descriptor_validity::descriptor_input(malformed).0@.len() == 0,
{
    let accepted = observation::descriptor_entry_refusal(true, clean);
    let invalid = observation::descriptor_entry_refusal(true, malformed);
    let unknown = observation::descriptor_entry_refusal(false, malformed);
    assert(accepted.is_none() && invalid == Some(Code::InvalidDescriptor) && unknown == Some(Code::Unregistered)); // checks descriptor_entry_rule as descriptor_entry_identity with check_descriptor_entry_prioritizes_absent_identity in observation::descriptor_identity_refuses_same_name_but_still_performs_the_read
}

pub fn check_descriptor_mark_uses_the_actual_deferred_reason() {
    use cma_effective_config::{Reason, State};
    let accepted = observation::accepts_descriptor_mark(State::Deferred(Reason::RequestRead), Some(Reason::RequestRead));
    let mismatch = observation::accepts_descriptor_mark(State::Deferred(Reason::BackgroundRead), Some(Reason::RequestRead));
    let effective = observation::accepts_descriptor_mark(State::Effective, None);
    assert(accepted && !mismatch && !effective); // checks descriptor_mark_rule as descriptor_mark_reason with check_descriptor_mark_uses_the_actual_deferred_reason in observation::marking_has_exact_deferred_reason_and_never_asserts_effectiveness
}

pub fn check_observation_plan_keeps_payload_and_refusal() {
    use cma_effective_config::{Origin, Reason, State};
    use observation::{Observed, PublicValue};
    let saved = Observed { state: State::Effective, origin: Some(Origin::Env), value: Some(PublicValue::Boolean(true)) };
    let first = observation::plan_published_observation(Scope::Serve, Mode::Execution, Some((false, Some(saved))), Some(Reason::RequestRead));
    let second = observation::plan_published_observation(Scope::Serve, Mode::Execution, Some((true, None)), Some(Reason::RequestRead));
    let outside = observation::plan_published_observation(Scope::Build, Mode::Execution, Some((true, None)), None);
    assert(first.0.value == Some(PublicValue::Boolean(true)) && first.0.origin == Some(Origin::Env) && first.1.is_none() && second.0.state == State::Deferred(Reason::MissingObservation) && second.1 == Some(Code::UnresolvedRead) && outside.0.state == State::NotApplicable(Reason::OutsideScope) && outside.1.is_none()); // checks published_observation_rule as observation_publication_plan with check_observation_plan_keeps_payload_and_refusal in observation::row_selection_prioritizes_scope_then_pending_then_saved_then_deferred
}


pub fn check_public_observation_routes_an_exact_refusal(
    secret: &cma_effective_config::Descriptor,
    public: &cma_effective_config::Descriptor,
)
    requires
        cma_effective_config::checked_descriptor_validity::descriptor_protection(secret, true),
        cma_effective_config::checked_descriptor_validity::descriptor_protection(public, false),
{
    use cma_effective_config::{Origin, State};
    use observation::{Observed, PublicValue};
    let uncallable = || -> Option<PublicValue> requires false { None };
    let projection = || -> (value: Option<PublicValue>) ensures value is None { None };
    let registered = |_input: &cma_effective_config::Descriptor| -> (found: bool) ensures found { true };
    let absent = |_input: &cma_effective_config::Descriptor| -> (found: bool) ensures !found { false };
    let secret_plan = observation::plan_public_observation(secret, Origin::SecretFile, uncallable, registered);
    let public_plan = observation::plan_public_observation(public, Origin::Env, projection, registered);
    let unregistered = observation::plan_public_observation(public, Origin::Default, projection, absent);
    assert(secret_plan.0 == (Observed { state: State::Effective, origin: Some(Origin::SecretFile), value: None }) && secret_plan.1.is_none() && public_plan.1 == Some(Code::ProjectionRefused) && unregistered.1.is_none()); // checks public_observation_rule as public-observation with check_public_observation_routes_an_exact_refusal in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

pub fn check_bundle_marker_uses_its_descriptor(secret: &cma_effective_config::Descriptor, public: &cma_effective_config::Descriptor)
    requires
        cma_effective_config::checked_descriptor_validity::descriptor_protection(secret, true),
        cma_effective_config::checked_descriptor_validity::descriptor_protection(public, false),
{
    let secret_marker = observation::descriptor_bundle_value(secret);
    let public_marker = observation::descriptor_bundle_value(public);
    assert(secret_marker.is_none() && (public_marker matches Some(marker) && marker@ == "[EXPANDED]"@)); // checks descriptor_bundle_rule as descriptor-bundle with check_bundle_marker_uses_its_descriptor in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

}
